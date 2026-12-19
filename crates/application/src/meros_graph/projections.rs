//! Owned views of a single verified observation. Each view has its own order:
//! graph indices, hierarchy positions and calendar positions are not interchangeable.
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use super::{RowPatch, calendar::Active};
use chrono_tz::Tz;
use mcbtodo_domain::{Id, time::DateSpan};
use mcbtodo_vault::{ChangeBatch, Vault};

use crate::{
    OutlineItem, ReminderSummary, WorkUnitGraph, project_outline, project_outline_row,
    project_reminders,
};

#[derive(Default)]
pub(super) struct Projections {
    pub(super) outline: Vec<OutlineItem>,
    calendar_version: Option<Id>,
    pub(super) reminders: Vec<ReminderSummary>,
    base: Option<(u64, DateSpan, Tz)>,
    positions: BTreeMap<Id, usize>,
    // Keep inactive bindings too: a target can reopen without touching its reminder.
    targets: BTreeMap<Id, Id>,
    reminders_by_target: BTreeMap<Id, Target>,
}

struct Target {
    active: bool,
    reminders: BTreeSet<Id>,
}

#[derive(Default)]
struct OutlineEdits {
    rows: BTreeMap<Id, OutlineItem>,
    deleted: Vec<Id>,
    reorder: bool,
}

#[derive(Default)]
pub(super) struct ProjectionChanges {
    pub(super) reset: bool,
    pub(super) outline: RowPatch,
    pub(super) calendar: bool,
    pub(super) calendar_base: Option<Id>,
    pub(super) reminders: bool,
    pub(super) outline_ns: u64,
    pub(super) reminders_ns: u64,
}

impl Projections {
    pub(super) fn refresh(
        &mut self,
        vault: &Vault,
        batch: &ChangeBatch,
        graph: &WorkUnitGraph,
        changed_graph: &[usize],
        reset: bool,
        calendar: &Active<'_>,
    ) -> ProjectionChanges {
        let window = calendar.window;
        let start = Instant::now();
        let mut changes = ProjectionChanges::default();
        // A graph query can precede the first multiview query, or consume one
        // or more observations between queries. Always check our own baseline.
        let lost = reset
            || self.base.is_none_or(|(revision, _, tz)| {
                Some(revision) != batch.base || tz != vault.timezone()
            });
        let patches = if lost {
            None
        } else {
            self.outline_patches(vault, batch, graph, changed_graph)
        };
        changes.reset = patches.is_none() || self.base.is_none_or(|(_, old, _)| old != window);
        changes.outline_ns = start.elapsed().as_nanos() as u64;
        changes.calendar = changes.reset || self.calendar_version != Some(calendar.version);
        changes.calendar_base = self.calendar_version;
        self.calendar_version = Some(calendar.version);

        let start = Instant::now();
        if let Some(patches) = patches {
            changes.outline = self.apply_outline(patches);
        } else {
            self.outline = project_outline(vault);
            self.positions = self
                .outline
                .iter()
                .enumerate()
                .map(|(i, row)| (row.id, i))
                .collect();
        }
        changes.outline_ns += start.elapsed().as_nanos() as u64;

        let start = Instant::now();
        if lost {
            self.reminders = project_reminders(vault);
            self.targets.clear();
            self.reminders_by_target.clear();
            for doc in vault.reminder_definitions() {
                if let Some(target) = doc.data.target_id {
                    self.bind(vault, doc.data.id, target);
                }
            }
            changes.reminders = true;
        } else {
            changes.reminders = self.patch_reminders(vault, batch);
        }
        changes.reminders_ns = start.elapsed().as_nanos() as u64;
        self.base = Some((batch.revision, window, vault.timezone()));
        changes
    }

    /// Only the edited documents need source digests, even when adjacent
    /// subtrees will shift in the final display order.
    fn outline_patches(
        &self,
        vault: &Vault,
        batch: &ChangeBatch,
        graph: &WorkUnitGraph,
        changed_graph: &[usize],
    ) -> Option<OutlineEdits> {
        let mut patches = OutlineEdits::default();
        let mut readiness_changes = BTreeSet::new();
        for &id in batch.documents.keys() {
            let old = self.positions.get(&id).map(|&i| &self.outline[i]);
            let prior = old.and_then(|row| row.work_item.as_ref());
            let mixed = vault.has_native_work_items()
                || prior.is_some_and(|item| item.source == mcbtodo_domain::WorkItemSource::Native);
            let Some(row) = vault.outline_entry(id) else {
                if old.is_some() {
                    if mixed {
                        return None;
                    }
                    patches.deleted.push(id);
                }
                continue;
            };
            let after = row.work_item.as_ref();
            let moved = old.is_none_or(|old| {
                (old.depth, old.project_id, old.task_id) != (row.depth, row.project_id, row.task_id)
                    || prior.map(|w| (w.source, w.parent_id))
                        != after.map(|w| (w.source, w.parent_id))
            });
            let status_changed = prior.map(|w| w.status) != after.map(|w| w.status);
            // The legacy ordering key and reverse dependency map do not cover
            // native containment or mixed dependencies. Only patch rows whose
            // neighbours and successors are known to be unchanged in that case.
            if mixed && (moved || status_changed) {
                return None;
            }
            patches.reorder |= moved;
            let next = project_outline_row(vault, row);
            if status_changed {
                readiness_changes.extend(vault.task_graph().dependents(id).iter().copied());
            }
            if Some(&next) != old {
                patches.rows.insert(id, next);
            }
        }
        for &index in changed_graph {
            let node = graph.nodes.get(index)?;
            if patches.rows.contains_key(&node.id) {
                continue;
            }
            let i = *self.positions.get(&node.id)?;
            let old = &self.outline[i];
            // Readiness also lists the remaining blockers. A change can
            // leave the boolean blocked flag set while changing the list.
            let row = vault.outline_entry(node.id)?;
            if old.blocked != node.blocked || old.work_item != row.work_item {
                patches.rows.insert(
                    node.id,
                    OutlineItem {
                        blocked: node.blocked,
                        work_item: row.work_item,
                        ..old.clone()
                    },
                );
            }
        }
        // A still-blocked successor may have fewer remaining prerequisites.
        for id in readiness_changes {
            if patches.rows.contains_key(&id) {
                continue;
            }
            let old = &self.outline[*self.positions.get(&id)?];
            let row = vault.outline_entry(id)?;
            if row.work_item != old.work_item {
                patches.rows.insert(
                    id,
                    OutlineItem {
                        work_item: row.work_item,
                        blocked: row.blocked,
                        ..old.clone()
                    },
                );
            }
        }
        Some(patches)
    }

    fn apply_outline(&mut self, mut edits: OutlineEdits) -> RowPatch {
        let mut patch = RowPatch::default();
        // None before Some places Projects before their Tasks. A Task
        // precedes its own WorkUnits; siblings use UUID order.
        let key = |row: &OutlineItem| (row.project_id, row.task_id, row.depth, row.id);
        if edits.reorder && edits.rows.len() == 1 && edits.deleted.is_empty() {
            let (id, row) = edits.rows.pop_first().expect("one row");
            if let Some(&i) = self.positions.get(&id) {
                self.outline.remove(i);
            }
            let dest = self.outline.partition_point(|item| key(item) < key(&row));
            self.outline.insert(dest, row);
            patch.shift(&mut self.positions, id, Some(dest));
            return patch;
        }
        if let [id] = edits.deleted.as_slice()
            && !edits.reorder
        {
            self.outline.remove(self.positions[id]);
            patch.shift(&mut self.positions, *id, None);
            edits.deleted.clear();
        }
        let mut edited = Vec::with_capacity(edits.rows.len());
        for (id, row) in edits.rows {
            if let Some(&i) = self.positions.get(&id) {
                self.outline[i] = row;
                edited.push(id);
            } else {
                self.outline.push(row);
            }
        }
        if edits.reorder || !edits.deleted.is_empty() {
            // The batch is keyed by UUID, so the deletion list is sorted.
            if !edits.deleted.is_empty() {
                self.outline
                    .retain(|row| edits.deleted.binary_search(&row.id).is_err());
            }
            if edits.reorder {
                self.outline.sort_by_key(key);
            }
            let order: Vec<_> = self.outline.iter().map(|row| row.id).collect();
            patch.arrange(&self.positions, &order, &edits.deleted);
            for id in edits.deleted {
                self.positions.remove(&id);
            }
            for (i, id) in order.into_iter().enumerate() {
                self.positions.insert(id, i);
            }
        }
        patch
            .changed
            .extend(edited.iter().map(|id| self.positions[id]));
        patch.finish();
        patch
    }
}
impl Projections {
    fn bind(&mut self, vault: &Vault, id: Id, target: Id) {
        self.targets.insert(id, target);
        self.reminders_by_target
            .entry(target)
            .or_insert_with(|| Target {
                active: vault.reminder_target_active(target),
                reminders: BTreeSet::new(),
            })
            .reminders
            .insert(id);
    }

    fn patch_reminders(&mut self, vault: &Vault, batch: &ChangeBatch) -> bool {
        let mut affected = BTreeSet::new();
        for &id in batch.documents.keys() {
            if let Some(target) = self.reminders_by_target.get_mut(&id) {
                let active = vault.reminder_target_active(id);
                if active != target.active {
                    affected.extend(&target.reminders);
                    target.active = active;
                }
            }
            if self.targets.contains_key(&id)
                || vault.reminder_definition(id).is_some()
                || self
                    .reminders
                    .binary_search_by_key(&id, |doc| doc.id)
                    .is_ok()
            {
                affected.insert(id);
            }
        }
        let mut changed = false;
        let mut removed = BTreeSet::new();
        let mut added = Vec::new();
        for id in affected {
            let doc = vault.reminder_definition(id);
            let target = doc.and_then(|doc| doc.data.target_id);
            if self.targets.get(&id).copied() != target {
                if let Some(old) = self.targets.remove(&id) {
                    let prior = self
                        .reminders_by_target
                        .get_mut(&old)
                        .expect("known target");
                    prior.reminders.remove(&id);
                    if prior.reminders.is_empty() {
                        self.reminders_by_target.remove(&old);
                    }
                }
                if let Some(target) = target {
                    self.bind(vault, id, target);
                }
            }
            let position = self.reminders.binary_search_by_key(&id, |doc| doc.id);
            let Some(doc) =
                doc.filter(|_| target.is_none_or(|key| self.reminders_by_target[&key].active))
            else {
                if position.is_ok() {
                    removed.insert(id);
                }
                continue;
            };
            if let Ok(i) = position {
                let old = &self.reminders[i];
                if old.target_id == target
                    && old.title == doc.title
                    && old.schedule == doc.data.schedule
                {
                    continue;
                }
            }
            let next = ReminderSummary {
                id,
                target_id: target,
                title: doc.title.clone(),
                schedule: doc.data.schedule,
            };
            match position {
                Ok(i) => self.reminders[i] = next,
                Err(_) => added.push(next),
            }
            changed = true;
        }
        if !removed.is_empty() {
            self.reminders.retain(|row| !removed.contains(&row.id));
            changed = true;
        }
        if !added.is_empty() {
            // Sort the two UUID runs together instead of shifting the tail
            // once for each reminder of a reopened target.
            self.reminders.extend(added);
            self.reminders.sort_by_key(|row| row.id);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{meros_graph::calendar::Calendars, project_calendar, project_work_unit_graph};
    use mcbtodo_vault::DocumentChange;
    use std::{fs, path::Path};
    use tempfile::TempDir;

    const READ: &str = "projects/demo/units/read-spec.md";
    const BUILD: &str = "projects/demo/units/implement.md";
    const REMINDER: &str = "reminders/review.md";
    const EVENT: &str = "calendar/planning.md";
    const OCCURRENCE: &str = "projects/demo/tasks/occurrence.md";

    fn window(start: &str, end: &str) -> DateSpan {
        DateSpan::new(start.parse().unwrap(), end.parse().unwrap()).unwrap()
    }

    struct Fixture {
        dir: TempDir,
        cache: Projections,
        calendars: Calendars,
        last: Option<Id>,
        graph: WorkUnitGraph,
        window: DateSpan,
        revision: u64,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let source =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/projection-vault");
            // No Vault identity and no pre-existing graph or projection baseline.
            for file in [
                "projects/demo/project.md",
                "projects/demo/tasks/template.md",
                OCCURRENCE,
                READ,
                BUILD,
                REMINDER,
                EVENT,
                "inbox/capture.md",
            ] {
                let dest = dir.path().join(file);
                fs::create_dir_all(dest.parent().unwrap()).unwrap();
                fs::copy(source.join(file), dest).unwrap();
            }
            let mut fixture = Self {
                dir,
                cache: Projections::default(),
                calendars: Calendars::default(),
                last: None,
                graph: WorkUnitGraph::default(),
                window: window("2026-11-01", "2026-11-30"),
                revision: 7,
            };
            let initial = fixture.refresh(&[]);
            assert!(initial.reset && initial.calendar && initial.reminders);
            fixture
        }

        fn edit(&self, file: &str, from: &str, to: &str) -> Id {
            let path = self.dir.path().join(file);
            let text = fs::read_to_string(&path).unwrap();
            let id = text
                .lines()
                .find_map(|line| line.strip_prefix("id: "))
                .unwrap();
            assert!(text.contains(from));
            fs::write(path, text.replace(from, to)).unwrap();
            id.parse().unwrap()
        }

        fn refresh(&mut self, ids: &[Id]) -> ProjectionChanges {
            let vault = Vault::load(self.dir.path(), chrono_tz::UTC).unwrap();
            let batch = ChangeBatch {
                base: Some(self.revision),
                revision: self.revision + 1,
                documents: ids
                    .iter()
                    .map(|&id| {
                        let kind = if vault.source(id).is_some() {
                            DocumentChange::External
                        } else {
                            DocumentChange::Deleted
                        };
                        (id, kind)
                    })
                    .collect(),
                ..ChangeBatch::default()
            };
            let graph = project_work_unit_graph(&vault);
            let changed_graph: Vec<_> = graph
                .nodes
                .iter()
                .enumerate()
                .filter_map(|(i, node)| (Some(node) != self.graph.nodes.get(i)).then_some(i))
                .collect();
            self.calendars.observe(&batch);
            let calendar = self
                .calendars
                .activate(&vault, self.window, &mut Default::default())
                .unwrap();
            let changes =
                self.cache
                    .refresh(&vault, &batch, &graph, &changed_graph, false, &calendar);
            assert_eq!(self.cache.outline, project_outline(&vault));
            self.last = calendar.items.last().map(|item| item.id);
            assert_eq!(
                calendar.items,
                project_calendar(&vault, self.window).unwrap()
            );
            assert_eq!(self.cache.reminders, project_reminders(&vault));
            self.graph = graph;
            self.revision = batch.revision;
            changes
        }
    }

    #[test]
    fn source_revisions_paths_and_indirect_blocked_changes_patch_only_affected_rows() {
        let mut f = Fixture::new();
        let id = f.edit(READ, "status: completed", "status: todo");
        let changes = f.refresh(&[id]);
        assert!(!changes.reset && !changes.calendar && !changes.reminders);
        assert_eq!(changes.outline.changed.len(), 2);
        assert!(f.cache.outline[changes.outline.changed[1]].blocked);

        let row = f.cache.positions[&id];
        f.edit(READ, "Body text", "Updated body text");
        let changes = f.refresh(&[id]);
        assert_eq!(changes.outline.changed, [row]);
        assert!(!changes.calendar && !changes.reminders);

        let path = f.dir.path().join(READ);
        fs::rename(&path, path.with_file_name("new-name.md")).unwrap();
        assert_eq!(f.refresh(&[id]).outline.changed, [row]);
        assert!(f.cache.outline[row].source_path.ends_with("new-name.md"));
        let unchanged = f.refresh(&[id]);
        assert!(!unchanged.reset && unchanged.outline.is_empty());
    }

    #[test]
    fn inactive_retargeted_and_removed_reminders_follow_their_actual_targets() {
        let mut f = Fixture::new();
        let unit = f.edit(BUILD, "status: in_progress", "status: completed");
        let changes = f.refresh(&[unit]);
        assert!(changes.reminders && !changes.calendar && !changes.reset);
        assert!(f.cache.reminders.is_empty());
        let reminder = f.edit(REMINDER, "000000000002", "000000000001");
        assert!(!f.refresh(&[reminder]).reminders);
        f.edit(BUILD, "status: completed", "status: todo");
        assert!(!f.refresh(&[unit]).reminders);
        let other = f.edit(READ, "status: completed", "status: todo");
        assert!(f.refresh(&[other]).reminders);
        assert_eq!(f.cache.reminders[0].target_id, Some(other));
        fs::remove_file(f.dir.path().join(REMINDER)).unwrap();
        assert!(f.refresh(&[reminder]).reminders);
        assert!(f.cache.reminders_by_target.is_empty());
    }

    #[test]
    fn reminder_batch_combines_reopening_closing_and_detached_definitions_in_uuid_order() {
        let mut f = Fixture::new();
        let read = "30000000-0000-4000-8000-000000000001";
        let build = "30000000-0000-4000-8000-000000000002";
        let template = fs::read_to_string(f.dir.path().join(REMINDER)).unwrap();
        let mut extra = Vec::new();
        for (i, target) in [Some(read), None, Some(build), Some(read)]
            .into_iter()
            .enumerate()
        {
            let id = Id::from_u128(i as u128 + 1);
            let text = template
                .replace("50000000-0000-4000-8000-000000000001", &id.to_string())
                .replace(
                    &format!("target_id: {build}"),
                    &target.map_or_else(String::new, |id| format!("target_id: {id}")),
                );
            fs::write(f.dir.path().join(format!("reminders/{i}.md")), text).unwrap();
            extra.push(id);
        }
        assert!(f.refresh(&extra).reminders);
        let reopened = f.edit(READ, "status: completed", "status: todo");
        let closed = f.edit(BUILD, "status: in_progress", "status: completed");
        assert!(f.refresh(&[reopened, closed]).reminders);
        assert_eq!(f.cache.reminders.len(), 3);
        fs::remove_file(f.dir.path().join("reminders/1.md")).unwrap();
        assert!(f.refresh(&[extra[1]]).reminders);
        assert_eq!(f.cache.reminders.len(), 2);
    }

    #[test]
    fn calendar_preserves_order_after_local_edits_and_window_membership_changes() {
        let mut f = Fixture::new();
        let id = f.edit(
            BUILD,
            "Implement Projection",
            "Title for calendar and search",
        );
        let occurrence = f.edit(OCCURRENCE, "Weekly Review", "One review");
        let event = f.edit(EVENT, "Planning Event", "Planning series");
        let changes = f.refresh(&[id, occurrence, event]);
        assert_eq!(changes.outline.changed.len(), 2);
        assert!(changes.calendar && !changes.reset && !changes.reminders);
        f.edit(BUILD, "2026-11-25", "2026-12-02");
        assert!(f.refresh(&[id]).calendar);
        f.edit(BUILD, "2026-12-02", "2026-12-03");
        assert!(!f.refresh(&[id]).calendar);
        fs::remove_file(f.dir.path().join(EVENT)).unwrap();
        assert!(f.refresh(&[event]).calendar);
    }

    #[test]
    fn recurring_and_one_off_events_swap_sections_even_with_equal_row_counts() {
        let mut f = Fixture::new();
        f.window = window("2026-11-25", "2026-11-25");
        assert!(f.refresh(&[]).reset);
        let source = fs::read_to_string(f.dir.path().join(EVENT)).unwrap();
        let rule =
            &source[source.find("recurrence:").unwrap()..source.find("availability:").unwrap()];
        let other = source.replace(rule, "").replace(
            "40000000-0000-4000-8000-000000000001",
            "40000000-0000-4000-8000-000000000002",
        );
        fs::write(f.dir.path().join("calendar/one-off.md"), other).unwrap();
        let other = "40000000-0000-4000-8000-000000000002".parse().unwrap();
        assert!(f.refresh(&[other]).calendar);
        let id = f.edit(EVENT, rule, "");
        assert!(f.refresh(&[id]).calendar);
        assert_eq!(f.last, Some(other));
        fs::write(f.dir.path().join(EVENT), source).unwrap();
        assert!(f.refresh(&[id]).calendar);
        assert_eq!(f.last, Some(id));
    }

    #[test]
    fn today_updates_the_active_calendar_once_without_reordering_title_edits() -> anyhow::Result<()>
    {
        use crate::meros_graph::{CommandUpdate, DailyRequest, MerosWorkUnitGraph};
        use chrono_tz::UTC;
        use mcbtodo_domain::{CalendarKind, DailyQuery, DailyResult};
        use mcbtodo_vault::CaptureMode;

        let f = Fixture::new();
        let root = f.dir.path();
        let service = MerosWorkUnitGraph::new()?;
        let views = |base| service.views(root, UTC, f.window, base, CaptureMode::Verify);
        let first = views(None)?;
        let day = window("2026-11-25", "2026-11-25");
        let today = |published, base| {
            service
                .submit_daily(
                    root,
                    UTC,
                    CaptureMode::Verify,
                    DailyRequest {
                        query: DailyQuery::Today {
                            date: Some(day.start()),
                        },
                        version: None,
                        offset: 0,
                        limit: 10,
                    },
                    Some(published),
                    Some((f.window, base)),
                )?
                .wait()?
        };
        assert_eq!(first.timings.calendar_work.full, 1);
        let revision = first.timings.source_revision;
        let attached = today(revision, first.version)?;
        assert_eq!(attached.calendar_work.full, 0);
        assert_eq!(attached.calendar_work.sorted_days, 1);
        let mut base = first.calendar.unwrap();
        assert_eq!(attached.calendar_work.scanned_rows, base.len());
        let DailyResult::Today { items, .. } = attached.page?.data else {
            unreachable!()
        };
        // Calendar uses document order. Today interleaves the event ahead of
        // the work deadline, which was emitted first by the Vault.
        assert_eq!(
            items.iter().map(|item| item.kind).collect::<Vec<_>>(),
            [
                CalendarKind::ActivePeriod,
                CalendarKind::Event,
                CalendarKind::Deadline
            ]
        );

        let changed = f.edit(BUILD, "Implement Projection", "Updated");
        let refreshed = today(revision, first.version)?;
        assert_eq!(refreshed.calendar_work.expanded_documents, 1);
        assert_eq!(refreshed.calendar_work.sorted_days, 0);
        assert_eq!(refreshed.calendar_work.scanned_rows, 0);
        let DailyResult::Today { items, .. } = refreshed.page?.data else {
            unreachable!()
        };
        assert_eq!(items.last().unwrap().id, changed);
        assert_eq!(items.last().unwrap().title, "Updated");
        let Some(CommandUpdate::Views(update)) = refreshed.subscribers else {
            unreachable!()
        };
        assert_eq!(update.base, Some(first.version));
        assert_eq!(update.timings.calendar_work.hits, 1);
        assert_eq!(update.timings.calendar_work.expanded_documents, 0);
        assert_eq!(update.timings.calendar_work.full, 0);
        let fresh = Vault::load(root, UTC)?;
        // One title contributes both a deadline and a time block in this month.
        assert!(update.calendar.is_none());
        assert_eq!(update.calendar_rows.len(), 2);
        for (i, row) in &update.calendar_rows {
            assert_eq!(base[*i].id, changed);
            assert_eq!(row.id, changed);
            base[*i] = row.clone();
        }
        assert_eq!(base, project_calendar(&fresh, f.window)?);
        // A concurrent non-overlapping window must not evict the active month.
        let tomorrow = window("2026-11-26", "2026-11-26");
        let elsewhere = window("2026-12-01", "2026-12-31");
        for span in [day, tomorrow, elsewhere, window("2026-11-25", "2026-11-27")] {
            let read = service
                .submit_read(
                    root,
                    UTC,
                    CaptureMode::Verify,
                    Some(refreshed.source_revision),
                    Some((f.window, update.version)),
                    move |mut read| read.calendar(span, UTC),
                )?
                .wait()??;
            let rows = read.page?;
            assert_eq!(rows, project_calendar(&fresh, span)?);
            assert!(read.subscribers.is_none());
            assert_eq!(read.calendar_work.full, usize::from(span == elsewhere));
            if span == day {
                assert_eq!(read.calendar_work.scanned_rows, 0);
            }
            if span == tomorrow {
                assert_eq!(
                    rows.iter()
                        .filter(|r| r.kind == CalendarKind::Event)
                        .count(),
                    2
                );
            }
        }
        let warm = today(refreshed.source_revision, update.version)?;
        assert_eq!(warm.calendar_work.sorted_days, 0);
        assert_eq!(warm.calendar_work.scanned_rows, 0);
        assert_eq!(
            warm.page?.data,
            DailyResult::Today {
                date: day.start(),
                items
            }
        );
        let replay = views(Some(first.version))?;
        assert_eq!(replay.calendar_rows, update.calendar_rows);
        assert!(replay.calendar.is_none());
        assert_eq!(replay.version, update.version);
        let current = views(Some(update.version))?;
        assert!(current.calendar_rows.is_empty() && current.calendar.is_none());
        f.edit(BUILD, "2026-11-25", "2026-11-26");
        let moved = views(Some(update.version))?;
        assert_eq!(moved.calendar_rows.len(), 1);
        assert!(moved.calendar.is_none());
        let moved_today = today(moved.timings.source_revision, moved.version)?;
        let DailyResult::Today { items, .. } = moved_today.page?.data else {
            unreachable!()
        };
        assert!(items.iter().all(|item| item.id != changed));
        let lost = views(Some(first.version))?;
        assert!(lost.calendar_rows.is_empty() && lost.base.is_none());
        assert_eq!(
            lost.calendar,
            Some(project_calendar(&Vault::load(root, UTC)?, f.window)?)
        );
        f.edit(BUILD, "2026-11-26", "2026-12-02");
        let resized = views(Some(moved.version))?;
        assert!(resized.calendar_rows.is_empty());
        assert_eq!(
            resized.calendar,
            Some(project_calendar(&Vault::load(root, UTC)?, f.window)?)
        );
        Ok(())
    }

    #[test]
    fn recurring_block_identity_change_with_equal_count_replaces_the_window() -> anyhow::Result<()>
    {
        use crate::meros_graph::MerosWorkUnitGraph;
        use chrono_tz::UTC;
        use mcbtodo_vault::CaptureMode;

        let root = tempfile::tempdir()?;
        let path = root.path().join("time-blocks");
        fs::create_dir(&path)?;
        let source = |start, through| {
            format!(
                r#"---
schema: mcbtodo.time-block/v1
id: 77000000-0000-4000-8000-000000000001
span:
  start: "2026-11-{start}T22:00:00+00:00"
  end: "2026-11-{through}T00:00:00+00:00"
  timezone: UTC
recurrence:
  start: "2026-11-{start}"
  through: "2026-11-{through}"
  frequency: daily
  interval: 1
  dst: {{gap: skip, fold: earlier}}
---
# Evening
"#
            )
        };
        let file = path.join("77000000-0000-4000-8000-000000000001.md");
        fs::write(&file, source(20, 21))?;
        let service = MerosWorkUnitGraph::new()?;
        let month = window("2026-11-01", "2026-11-30");
        let views = |base| service.views(root.path(), UTC, month, base, CaptureMode::Verify);
        let first = views(None)?;
        let day = window("2026-11-21", "2026-11-21");
        let read = service
            .submit_read(
                root.path(),
                UTC,
                CaptureMode::Verify,
                Some(first.timings.source_revision),
                Some((month, first.version)),
                move |mut read| read.calendar(day, UTC),
            )?
            .wait()??;
        // The previous block ends exactly at midnight and is excluded.
        let items = read.page?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].occurrence_key.unwrap().original_date, day.start());
        fs::write(&file, source(21, 22))?;
        let update = views(Some(first.version))?;
        assert_eq!(update.base, Some(first.version));
        assert!(update.calendar_rows.is_empty());
        let old = first.calendar.unwrap();
        let new = update.calendar.unwrap();
        assert_eq!(old.len(), new.len());
        assert_ne!(old[0].occurrence_key, new[0].occurrence_key);
        assert_eq!(
            new,
            project_calendar(&Vault::load(root.path(), UTC)?, month)?
        );
        Ok(())
    }

    #[test]
    fn one_day_window_is_promoted_and_missed_revisions_force_a_rebuild() -> anyhow::Result<()> {
        use crate::meros_graph::{CalendarStats, daily::Index};
        use chrono_tz::UTC;
        use mcbtodo_vault::{CaptureMode, VaultSession};

        let f = Fixture::new();
        let session = VaultSession::default();
        let observe = || session.observe_local(f.dir.path(), UTC, CaptureMode::Verify);
        let mut index = Index::default();
        let span = window("2026-11-20", "2026-11-20");
        let mut work = CalendarStats::default();
        let obs = observe()?;
        let initial = index.calendar(&obs, span, &mut work)?;
        let items = index
            .calendars
            .agenda(&obs.vault, span.start(), &mut work)?
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(items, initial);
        let activated = index.calendars.activate(&obs.vault, span, &mut work)?;
        assert_eq!(activated.items, initial);
        assert_eq!((work.full, work.hits, work.scanned_rows), (1, 2, 0));
        // Parallel readers can advance the session without delivering this
        // change batch to the daily index. Never patch from an unknown base.
        f.edit(BUILD, "Implement Projection", "Renamed");
        let missed = observe()?;
        let now = observe()?;
        assert_eq!(now.changes.base, Some(missed.changes.revision));
        assert_ne!(now.changes.base, Some(obs.changes.revision));
        let latest = index.calendar(&now, span, &mut work)?;
        assert_eq!(work.full, 2);
        assert_eq!(
            latest,
            project_calendar(&Vault::load(f.dir.path(), UTC)?, span)?
        );
        assert_ne!(latest, initial);
        Ok(())
    }

    #[test]
    fn reparenting_moves_one_row_but_missing_baseline_and_window_changes_reset_positions() {
        let mut f = Fixture::new();
        let unit = f.edit(
            BUILD,
            "02051d37-d7d9-4331-88f5-ce38a1a36f05",
            "f9ecb4cd-b6d7-5f33-b4fa-c7a9d22d066a",
        );
        let moved = f.refresh(&[unit]);
        assert!(!moved.reset && !moved.calendar && !moved.reminders);
        assert_eq!(moved.outline.removed.len(), 1);
        assert_eq!(moved.outline.inserted.len(), 1);
        f.revision += 1;
        assert!(f.refresh(&[]).reset);
        f.window = window("2026-12-01", "2026-12-31");
        assert!(f.refresh(&[]).reset);
        let before = f.cache.base;
        let vault = Vault::load(f.dir.path(), chrono_tz::UTC).unwrap();
        assert!(
            f.calendars
                .activate(
                    &vault,
                    window("2025-01-01", "2026-12-31"),
                    &mut Default::default(),
                )
                .is_err()
        );
        assert_eq!(f.cache.base, before);
        assert!(!f.refresh(&[]).reset);
    }
}
