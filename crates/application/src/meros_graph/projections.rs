//! Owned views of a single verified observation. Each view has its own order:
//! graph indices, hierarchy positions and calendar positions are not interchangeable.
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    time::Instant,
};

use super::RowPatch;
use anyhow::Result;
use chrono_tz::Tz;
use mcbtodo_domain::{Id, time::DateSpan};
use mcbtodo_vault::{ChangeBatch, Vault};

use crate::{
    CalendarItem, OutlineItem, ReminderSummary, WorkUnitGraph, project_calendar, project_outline,
    project_outline_row, project_reminders,
};

#[derive(Default)]
pub(super) struct Projections {
    pub(super) outline: Vec<OutlineItem>,
    pub(super) calendar: CalendarProjection,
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
    pub(super) reminders: bool,
    pub(super) outline_ns: u64,
    pub(super) calendar_ns: u64,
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
        window: DateSpan,
    ) -> Result<ProjectionChanges> {
        let start = Instant::now();
        let mut changes = ProjectionChanges::default();
        // A graph query can precede the first multiview query, or consume one
        // or more observations between queries. Always check our own baseline.
        let patches = if reset
            || self.base.is_none()
            || self.base
                != batch
                    .base
                    .map(|revision| (revision, window, vault.timezone()))
        {
            None
        } else {
            self.outline_patches(vault, batch, graph, changed_graph)
        };
        changes.reset = patches.is_none();
        changes.outline_ns = start.elapsed().as_nanos() as u64;

        // Recurrence expansion and window validation are fallible. Finish all
        // fallible work before publishing any view from the new observation.
        let start = Instant::now();
        if changes.reset {
            self.calendar
                .replace_calendar(vault, project_calendar(vault, window)?);
            changes.calendar = true;
        } else {
            changes.calendar = self.calendar.patch_calendar(vault, batch, window)?;
        }
        changes.calendar_ns = start.elapsed().as_nanos() as u64;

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
        if changes.reset {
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
        Ok(changes)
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
        // Native hierarchies can be project-less and arbitrarily deep.
        // The fast ordering key below only describes Project/Task/WorkUnit.
        if !batch.documents.is_empty()
            && (vault.has_native_work_items()
                || batch.documents.keys().any(|id| {
                    self.positions.get(id).is_some_and(|&i| {
                        self.outline[i].work_item.as_ref().is_some_and(|item| {
                            item.source == mcbtodo_domain::WorkItemSource::Native
                        })
                    })
                }))
        {
            return None;
        }
        let mut patches = OutlineEdits::default();
        let mut readiness_changes = BTreeSet::new();
        for &id in batch.documents.keys() {
            let old = self.positions.get(&id).map(|&i| &self.outline[i]);
            let Some((row, project, task)) = vault.outline_entry(id) else {
                if old.is_some() {
                    patches.deleted.push(id);
                }
                continue;
            };
            patches.reorder |= old.is_none_or(|old| {
                (old.depth, old.project_id, old.task_id) != (row.depth, Some(project), task)
            });
            let next = project_outline_row(vault, row);
            if old
                .and_then(|row| row.work_item.as_ref())
                .map(|item| item.status)
                != next.work_item.as_ref().map(|item| item.status)
            {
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
            let (row, _, _) = vault.outline_entry(node.id)?;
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
            let (row, _, _) = vault.outline_entry(id)?;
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
/// Shared incremental projection machinery. Daily CLI reads do not replace
/// the interactive calendar window.
#[derive(Default)]
pub(super) struct CalendarProjection {
    pub(super) items: Vec<CalendarItem>,
    calendar_slots: BTreeMap<Id, (Range<usize>, usize)>,
}

impl CalendarProjection {
    fn calendar_section(vault: &Vault, id: Id) -> usize {
        vault.outline_entry(id).map_or_else(
            || 3 + usize::from(vault.is_recurring_event(id)),
            |(row, _, _)| row.depth,
        )
    }

    pub(super) fn replace_calendar(&mut self, vault: &Vault, calendar: Vec<CalendarItem>) {
        self.calendar_slots.clear();
        for (i, item) in calendar.iter().enumerate() {
            self.calendar_slots
                .entry(item.id)
                .or_insert_with(|| (i..i, Self::calendar_section(vault, item.id)))
                .0
                .end = i + 1;
        }
        self.items = calendar;
    }

    pub(super) fn patch_calendar(
        &mut self,
        vault: &Vault,
        batch: &ChangeBatch,
        window: DateSpan,
    ) -> Result<bool> {
        let mut patches = Vec::new();
        let mut resized = BTreeMap::new();
        let mut moved = false;
        for &id in batch.documents.keys() {
            let next = vault.calendar_for(id, window)?;
            let (range, section) = self.calendar_slots.get(&id).cloned().unwrap_or_default();
            if range.len() != next.len() {
                resized.insert(id, next);
                continue;
            }
            moved |= !next.is_empty() && section != Self::calendar_section(vault, id);
            for (i, entry) in range.zip(next) {
                let old = &self.items[i];
                if (old.kind, old.busy, old.occurrence, old.title.as_str())
                    != (entry.kind, entry.busy, entry.occurrence, entry.title)
                {
                    patches.push((i, CalendarItem::from(entry)));
                }
            }
        }
        let mut changed = !patches.is_empty() || !resized.is_empty();
        for (i, entry) in patches {
            self.items[i] = entry;
        }
        if moved || !resized.is_empty() {
            // Reorder only the visible window. Other documents keep their
            // expanded occurrences, including those crossing a DST transition.
            let mut calendar = std::mem::take(&mut self.items);
            calendar.retain(|item| !resized.contains_key(&item.id));
            calendar.extend(resized.into_values().flatten().map(CalendarItem::from));
            // calendar_between groups Project, Task, WorkUnit, one-off event
            // and recurring event in that order, then by UUID. A stable sort
            // preserves the order of time blocks and occurrences for each UUID.
            let key = |item: &CalendarItem| (Self::calendar_section(vault, item.id), item.id);
            if !calendar.is_sorted_by_key(key) {
                calendar.sort_by_cached_key(key);
                changed = true;
            }
            self.replace_calendar(vault, calendar);
        }
        Ok(changed)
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
    use crate::project_work_unit_graph;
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
            let changes = self
                .cache
                .refresh(&vault, &batch, &graph, &changed_graph, false, self.window)
                .unwrap();
            assert_eq!(self.cache.outline, project_outline(&vault));
            assert_eq!(
                self.cache.calendar.items,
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
        assert_eq!(f.cache.calendar.items.last().unwrap().id, other);
        fs::write(f.dir.path().join(EVENT), source).unwrap();
        assert!(f.refresh(&[id]).calendar);
        assert_eq!(f.cache.calendar.items.last().unwrap().id, id);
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
            f.cache
                .refresh(
                    &vault,
                    &ChangeBatch::default(),
                    &f.graph,
                    &[],
                    true,
                    window("2025-01-01", "2026-12-31")
                )
                .is_err()
        );
        assert_eq!(f.cache.base, before);
        assert!(!f.refresh(&[]).reset);
    }
}
