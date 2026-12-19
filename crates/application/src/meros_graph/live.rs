//! One committed dependency graph per session. A source revision can advance
//! without changing Meros (body, title, deadlines and non-graph documents).
use super::*;
use mcbtodo_meros_adapter::{ChangeWindow, DependencyChanges, LiveGraph, LiveUnit};

#[derive(Default)]
pub(super) struct Worker {
    graph: Option<CachedGraph>,
    store: LiveGraph,
    revision: Option<u64>,
    generation: u64,
    projections: projections::Projections,
    pub(super) daily: daily::Index,
    patches: Option<ChangeWindow<Id, Patch>>,
}

/// One transition is sufficient for a watch refresh followed by many readers.
/// A slower client gets a new snapshot, never a patch against the wrong base.
struct Patch {
    graph: GraphPatch,
    outline: RowPatch,
    calendar_base: Option<Id>,
    reminders: bool,
}

#[derive(Default)]
struct GraphPatch {
    rows: RowPatch,
    // Belongs to the transition, including replays after a quiet refresh.
    state_only: bool,
}

fn rows<T: Clone>(all: &[T], patch: Option<&[usize]>) -> Vec<(usize, T)> {
    match patch {
        None => all.iter().cloned().enumerate().collect(),
        Some(indices) => indices.iter().map(|&i| (i, all[i].clone())).collect(),
    }
}

impl Worker {
    // A failure or a gap in the combined view invalidates its graph and
    // window. Daily queries check their own independent source cursor.
    fn reset_views(&mut self) {
        *self = Self {
            daily: std::mem::take(&mut self.daily),
            ..Self::default()
        };
    }

    pub(super) fn views(
        &mut self,
        writes: CaptureTimings,
        current: Result<VaultObservation, ProjectionError>,
        window: DateSpan,
        base: Option<Id>,
        waited: std::time::Duration,
    ) -> Result<ViewUpdate, MerosGraphError> {
        let mut result = current
            .map_err(MerosGraphError::from)
            .and_then(|current| self.project(current, window, base));
        match &mut result {
            Ok(update) => {
                update.timings.owner_wait_ns = waited.as_nanos() as u64;
                update.timings.writes = writes;
            }
            Err(_) => self.reset_views(),
        }
        result
    }

    fn project(
        &mut self,
        current: VaultObservation,
        window: DateSpan,
        base: Option<Id>,
    ) -> Result<ViewUpdate, MerosGraphError> {
        let mut changed = GraphPatch::default();
        let (mut timings, _, _) = self.update(&current, &mut changed)?;
        let graph = &self.graph.as_ref().expect("observed graph").graph;
        let views = &mut self.projections;
        let start = Instant::now();
        let calendar = self
            .daily
            .calendars
            .activate(&current.vault, window, &mut timings.calendar_work)
            .map_err(MerosGraphError::Vault)?;
        timings.calendar_ns = start.elapsed().as_nanos() as u64;
        let change = views.refresh(
            &current.vault,
            &current.changes,
            graph,
            &changed.rows.changed,
            timings.topology_rebuilt,
            &calendar,
        );
        timings.outline_ns = change.outline_ns;
        timings.reminders_ns = change.reminders_ns;
        let start = Instant::now();
        if change.reset {
            self.patches = None;
        }
        let has_patch = !changed.rows.is_empty()
            || !change.outline.is_empty()
            || change.calendar
            || change.reminders;
        if let Some(history) = &mut self.patches
            && has_patch
        {
            let patch = Patch {
                graph: changed,
                outline: change.outline,
                calendar_base: change.calendar_base,
                reminders: change.reminders,
            };
            history
                .publish(history.version(), Id::new_v4(), patch)
                .map_err(|err| MerosGraphError::Mismatch(err.to_string()))?;
        }
        let history = self
            .patches
            .get_or_insert_with(|| ChangeWindow::new(Id::new_v4(), 1));
        let version = history.version();
        let empty = Patch {
            graph: GraphPatch::default(),
            outline: RowPatch::default(),
            calendar_base: Some(calendar.version),
            reminders: false,
        };
        let patch = base
            .and_then(|v| history.since(v))
            .map(|mut changes| changes.next().map_or(&empty, |change| &change.value));
        let (graph, graph_state) = match patch {
            Some(p) if p.graph.state_only => {
                let flags = p
                    .graph
                    .rows
                    .changed
                    .iter()
                    .map(|&i| {
                        let node = &graph.nodes[i];
                        (i, node.id, node.status, node.blocked)
                    })
                    .collect();
                (Vec::new(), flags)
            }
            _ => (
                rows(&graph.nodes, patch.map(|p| p.graph.rows.changed.as_slice())),
                Vec::new(),
            ),
        };
        let outline = rows(&views.outline, patch.map(|p| p.outline.changed.as_slice()));
        let graph_removed = patch
            .map(|p| p.graph.rows.removed.clone())
            .unwrap_or_default();
        let graph_inserted = patch
            .map(|p| p.graph.rows.inserted.clone())
            .unwrap_or_default();
        let outline_removed = patch.map(|p| p.outline.removed.clone()).unwrap_or_default();
        let outline_inserted = patch
            .map(|p| p.outline.inserted.clone())
            .unwrap_or_default();
        let (calendar, calendar_rows) =
            match calendar.rows_since(patch.and_then(|p| p.calendar_base)) {
                Some(indices) => (None, rows(calendar.items, Some(indices))),
                None => (Some(calendar.items.to_vec()), Vec::new()),
            };
        let reminders = patch
            .is_none_or(|p| p.reminders)
            .then(|| views.reminders.clone());
        timings.response_ns = start.elapsed().as_nanos() as u64;
        Ok(ViewUpdate {
            base: patch.and(base),
            version,
            graph,
            graph_state,
            outline,
            graph_removed,
            graph_inserted,
            outline_removed,
            outline_inserted,
            calendar,
            calendar_rows,
            reminders,
            timings,
        })
    }

    pub(super) fn query(
        &mut self,
        session: &VaultSession,
        root: &Path,
        timezone: Tz,
    ) -> Result<WorkerSuccess, MerosGraphError> {
        let result = self.refresh(session, root, timezone);
        if result.is_err() {
            self.reset_views();
        }
        result
    }

    fn refresh(
        &mut self,
        session: &VaultSession,
        root: &Path,
        timezone: Tz,
    ) -> Result<WorkerSuccess, MerosGraphError> {
        let current = session.observe(root, timezone)?;
        let (mut timings, updated, rebuilt) = self.update(&current, &mut GraphPatch::default())?;
        let start = Instant::now();
        let graph = self
            .graph
            .as_ref()
            .expect("verified generation")
            .graph
            .clone();
        timings.response_ns = start.elapsed().as_nanos() as u64;
        Ok(WorkerSuccess {
            timings,
            graph,
            generation: self.generation,
            updated,
            rebuilt,
        })
    }

    fn update(
        &mut self,
        current: &VaultObservation,
        patch: &mut GraphPatch,
    ) -> Result<(GraphTimings, bool, bool), MerosGraphError> {
        let vault = &current.vault;
        let batch = &current.changes;
        let mut timings = GraphTimings {
            capture_ns: current.capture_ns,
            vault: current.timings.clone(),
            source_revision: batch.revision,
            publications: batch.publications,
            committed: batch.committed,
            external: batch.external,
            ..Default::default()
        };
        let start = Instant::now();
        let reset = self.graph.is_none() || self.revision != batch.base;
        if !reset && let Some(receipt) = &batch.receipt {
            timings.decision_id = Some(receipt.decision_id.clone());
        }
        let known = batch.dependencies.as_ref().filter(|_| !reset);
        timings.trusted_edges = known.map(|d| d.added.len() + d.removed.len());
        let rebuilt = reset && self.graph.is_some();
        if rebuilt {
            self.reset_views();
        }
        let daily = Instant::now();
        self.daily.observe(current);
        timings.daily_ns = daily.elapsed().as_nanos() as u64;
        let mut edits = Vec::new();
        let mut deleted = Vec::new();
        let mut inserted = Vec::new();
        let mut touched = Vec::new();
        if reset {
            edits.extend(vault.work_units().map(|doc| LiveUnit {
                id: doc.data.id,
                status: contract_status(doc.data.status),
                depends_on: Some(&doc.data.depends_on),
            }));
        } else {
            let cache = self.graph.as_ref().expect("known generation");
            for &id in batch.documents.keys() {
                let old = cache.positions.get(&id).map(|i| &cache.graph.nodes[*i]);
                let Some(doc) = vault.work_unit(id) else {
                    if old.is_some() {
                        deleted.push(id);
                    }
                    continue;
                };
                if old.is_some_and(|node| node.title != doc.title) {
                    touched.push(id);
                }
                if old.is_none() {
                    inserted.push(id);
                }
                // A verified batch delivers all changed pairs separately.
                // Otherwise compare canonical UUID order, ignoring declaration order.
                let same_edges = old.is_some_and(|node| {
                    known.is_some()
                        || (node.prerequisites.len() == doc.data.depends_on.len()
                            && node
                                .prerequisites
                                .iter()
                                .eq(vault.task_graph().prerequisites(id).expect("verified unit")))
                });
                if !same_edges || old.is_none_or(|node| node.status != doc.data.status) {
                    edits.push(LiveUnit {
                        id,
                        status: contract_status(doc.data.status),
                        depends_on: (!same_edges).then_some(doc.data.depends_on.as_slice()),
                    });
                }
            }
        }
        timings.mapped = edits.len();
        timings.removed = deleted.len();
        timings.mapping_ns = start.elapsed().as_nanos() as u64;
        let updated = !reset
            && (!edits.is_empty()
                || !deleted.is_empty()
                || timings.trusted_edges.is_some_and(|n| n > 0));
        let mut edges = DependencyChanges::default();
        if updated || reset {
            let start = Instant::now();
            let receipt = if let Some(d) = known {
                self.store.apply_known(
                    &edits,
                    &DependencyChanges {
                        added: d.added.iter().copied().collect(),
                        removed: d.removed.iter().copied().collect(),
                    },
                )?
            } else {
                self.store.apply(&edits, &deleted)?
            };
            timings.store_commit =
                Some((receipt.base_revision.as_u64(), receipt.revision.as_u64()));
            edges = receipt.value;
            self.generation += 1;
            timings.update_ns = start.elapsed().as_nanos() as u64;
        }
        if reset {
            let start = Instant::now();
            self.graph = Some(CachedGraph::new(project_work_unit_graph(vault)));
            timings.topology_rebuilt = true;
            timings.graph_ns = start.elapsed().as_nanos() as u64;
        } else if updated || !touched.is_empty() {
            let start = Instant::now();
            let cache = self.graph.as_mut().expect("known generation");
            let mut changed = Vec::new();
            // Keep deleted endpoints addressable until all reverse rows have
            // been patched. New nodes occupy temporary slots until reorder.
            for &id in &inserted {
                let doc = vault.work_unit(id).expect("validated unit");
                cache.positions.insert(id, cache.graph.nodes.len());
                cache.graph.nodes.push(WorkUnitGraphNode {
                    id,
                    title: doc.title.clone(),
                    prerequisites: Vec::new(),
                    dependents: Vec::new(),
                    status: doc.data.status,
                    blocked: false,
                });
            }
            let topology = !inserted.is_empty()
                || !deleted.is_empty()
                || !edges.added.is_empty()
                || !edges.removed.is_empty();
            let graph = vault.task_graph();
            let mut sources = std::collections::BTreeSet::new();
            let mut targets = std::collections::BTreeSet::new();
            for (source, target) in edges.removed.into_iter().chain(edges.added) {
                sources.insert(source);
                targets.insert(target);
            }
            // Only the changed declarations can gain or lose blockers.
            // Reverse rows have to be rendered but do not imply status changes.
            for id in sources {
                if let Some(prerequisites) = graph.prerequisites(id) {
                    let i = cache.position(id)?;
                    let incoming = &mut cache.graph.nodes[i].prerequisites;
                    incoming.clear();
                    incoming.extend(prerequisites);
                    changed.push(i);
                }
            }
            let statuses = edits
                .iter()
                .map(|edit| Ok((edit.id, self.store.status(edit.id)?)));
            timings.blocked_rechecks = cache.patch(
                vault,
                &touched,
                statuses,
                batch.blocked_changes.as_ref(),
                &mut changed,
            )?;
            for id in targets {
                let i = cache.position(id)?;
                let outgoing = &mut cache.graph.nodes[i].dependents;
                outgoing.clear();
                outgoing.extend_from_slice(graph.dependents(id));
                changed.push(i);
            }
            if topology {
                changed.sort_unstable();
                changed.dedup();
                if let Some(d) = known {
                    if let Some(range) = d.reordered.clone() {
                        let order = graph.order();
                        let ids: Vec<_> =
                            changed.iter().map(|&i| cache.graph.nodes[i].id).collect();
                        cache.reorder_interval(order, range, &mut patch.rows)?;
                        patch
                            .rows
                            .changed
                            .extend(ids.iter().map(|id| cache.positions[id]));
                        patch.rows.finish();
                    } else {
                        patch.rows.changed = changed;
                    }
                } else {
                    cache.reorder(
                        graph.order(),
                        &inserted,
                        &deleted,
                        &changed,
                        &mut patch.rows,
                    )?;
                }
            } else {
                patch.rows.changed = changed;
                patch.state_only = touched.is_empty();
            }
            timings.graph_ns = start.elapsed().as_nanos() as u64;
        }
        self.revision = Some(batch.revision);
        Ok((timings, updated, rebuilt))
    }
}

impl CachedGraph {
    /// Vault validated the DAG and supplied its canonical order. Move cached
    /// nodes and their completion bits into those slots without cloning edges.
    fn reorder(
        &mut self,
        order: &[Id],
        inserted: &[Id],
        deleted: &[Id],
        changed: &[usize],
        patch: &mut RowPatch,
    ) -> Result<(), MerosGraphError> {
        if inserted.is_empty()
            && deleted.is_empty()
            && self
                .graph
                .nodes
                .iter()
                .map(|node| node.id)
                .eq(order.iter().copied())
        {
            patch.changed.extend_from_slice(changed);
            return Ok(());
        }
        let ids: Vec<_> = changed.iter().map(|&i| self.graph.nodes[i].id).collect();
        for &id in deleted {
            let i = self.position(id)?;
            if !self.graph.nodes[i].dependents.is_empty() {
                return Err(MerosGraphError::Mismatch(format!(
                    "stale dependents of {id}"
                )));
            }
        }
        // The temporary slots for new nodes are outside the old client baseline.
        for id in inserted {
            self.positions.remove(id);
        }
        let old = self.graph.nodes.iter().map(|node| node.id);
        match (inserted, deleted) {
            ([id], [])
                if old
                    .take(self.positions.len())
                    .eq(order.iter().copied().filter(|key| key != id)) =>
            {
                let dest = order
                    .iter()
                    .position(|key| key == id)
                    .expect("validated node");
                self.graph.nodes[dest..].rotate_right(1);
                patch.shift(&mut self.positions, *id, Some(dest));
            }
            ([], [id])
                if self
                    .graph
                    .nodes
                    .iter()
                    .filter(|node| node.id != *id)
                    .map(|node| node.id)
                    .eq(order.iter().copied()) =>
            {
                let i = self.position(*id)?;
                self.graph.nodes.remove(i);
                patch.shift(&mut self.positions, *id, None);
            }
            _ => {
                patch.arrange(&self.positions, order, deleted);
                let start = self.graph.nodes.len() - inserted.len();
                self.positions
                    .extend(inserted.iter().enumerate().map(|(i, &id)| (id, start + i)));
                for id in deleted {
                    self.positions.remove(id);
                }
                self.permute(order, 0..order.len())?;
            }
        }
        patch
            .changed
            .extend(ids.iter().filter_map(|id| self.positions.get(id)));
        patch.finish();
        Ok(())
    }

    fn reorder_interval(
        &mut self,
        order: &[Id],
        range: std::ops::Range<usize>,
        patch: &mut RowPatch,
    ) -> Result<(), MerosGraphError> {
        // A long single move needs one rotation and one linear index pass.
        // For small changes keep every operation bounded by the changed slice.
        let next = &order[range.clone()];
        if next.len() >= 2 && next.len() * 2 >= order.len() {
            let rows = &mut self.graph.nodes[range.clone()];
            let last = next.len() - 1;
            if rows[0].id == next[last]
                && rows[1..]
                    .iter()
                    .map(|n| n.id)
                    .eq(next[..last].iter().copied())
            {
                rows.rotate_left(1);
                patch.shift(&mut self.positions, next[last], Some(range.end - 1));
                return Ok(());
            }
            if rows[last].id == next[0]
                && rows[..last]
                    .iter()
                    .map(|n| n.id)
                    .eq(next[1..].iter().copied())
            {
                rows.rotate_right(1);
                patch.shift(&mut self.positions, next[0], Some(range.start));
                return Ok(());
            }
        }
        patch.arrange_range(&self.positions, next, range.start, &[]);
        self.permute(order, range)
    }

    fn permute(
        &mut self,
        order: &[Id],
        range: std::ops::Range<usize>,
    ) -> Result<(), MerosGraphError> {
        for i in range {
            let id = order[i];
            if self.graph.nodes[i].id == id {
                continue;
            }
            let old = self.position(id)?;
            let displaced = self.graph.nodes[i].id;
            self.graph.nodes.swap(i, old);
            self.positions.insert(id, i);
            if let Some(position) = self.positions.get_mut(&displaced) {
                *position = old;
            }
        }
        self.graph.nodes.truncate(order.len());
        Ok(())
    }
}
