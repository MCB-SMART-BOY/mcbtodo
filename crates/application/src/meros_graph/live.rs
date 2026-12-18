//! One committed dependency graph per session. A source revision can advance
//! without changing Meros (body, title, deadlines and non-graph documents).
use super::*;
use mcbtodo_meros_adapter::{CandidateUnit, LiveGraph};

#[derive(Default)]
pub(super) struct Worker {
    graph: Option<CachedGraph>,
    store: LiveGraph,
    revision: Option<u64>,
    generation: u64,
    projections: projections::Projections,
    pub(super) daily: daily::Index,
    version: Option<Id>,
    previous: Option<Patch>,
}

/// One transition is sufficient for a watch refresh followed by many readers.
/// A slower client gets a new snapshot, never a patch against the wrong base.
struct Patch {
    base: Id,
    graph: GraphPatch,
    outline: RowPatch,
    calendar: bool,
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
        let change = views
            .refresh(
                &current.vault,
                &current.changes,
                graph,
                &changed.rows.changed,
                timings.topology_rebuilt,
                window,
            )
            .map_err(MerosGraphError::Vault)?;
        timings.outline_ns = change.outline_ns;
        timings.calendar_ns = change.calendar_ns;
        timings.reminders_ns = change.reminders_ns;
        let start = Instant::now();
        if change.reset || self.version.is_none() {
            self.version = Some(Id::new_v4());
            self.previous = None;
        } else if !changed.rows.is_empty()
            || !change.outline.is_empty()
            || change.calendar
            || change.reminders
        {
            self.previous = Some(Patch {
                base: self.version.unwrap(),
                graph: changed,
                outline: change.outline,
                calendar: change.calendar,
                reminders: change.reminders,
            });
            self.version = Some(Id::new_v4());
        }
        let version = self.version.unwrap();
        let empty = Patch {
            base: version,
            graph: GraphPatch::default(),
            outline: RowPatch::default(),
            calendar: false,
            reminders: false,
        };
        let patch = if base == Some(version) {
            Some(&empty)
        } else {
            self.previous.as_ref().filter(|p| Some(p.base) == base)
        };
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
        let calendar = patch
            .is_none_or(|p| p.calendar)
            .then(|| views.calendar.items.clone());
        let reminders = patch
            .is_none_or(|p| p.reminders)
            .then(|| views.reminders.clone());
        timings.response_ns = start.elapsed().as_nanos() as u64;
        Ok(ViewUpdate {
            base: patch.map(|p| p.base),
            version,
            graph,
            graph_state,
            outline,
            graph_removed,
            graph_inserted,
            outline_removed,
            outline_inserted,
            calendar,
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
        let rebuilt = reset && self.graph.is_some();
        if rebuilt {
            self.reset_views();
        }
        let daily = Instant::now();
        self.daily.observe(current);
        timings.daily_ns = daily.elapsed().as_nanos() as u64;
        let mut units = Vec::new();
        let mut removed = Vec::new();
        let mut deleted = Vec::new();
        let mut inserted = Vec::new();
        let mut touched = Vec::new();
        let mut topology = reset;
        if reset {
            units.extend(vault.work_units());
            inserted.extend_from_slice(vault.task_graph().order());
        } else {
            let cache = self.graph.as_ref().expect("known generation");
            for &id in batch.documents.keys() {
                let old = cache.positions.get(&id).map(|i| &cache.graph.nodes[*i]);
                let Some(doc) = vault.work_unit(id) else {
                    if old.is_some() {
                        removed.push(id.to_string());
                        deleted.push(id);
                        topology = true;
                    }
                    continue;
                };
                if old.is_some_and(|node| node.title != doc.title) {
                    touched.push(id);
                }
                if old.is_none() {
                    inserted.push(id);
                }
                let key = id.to_string();
                // Both sets are duplicate-free. The graph is sorted by UUID,
                // while Markdown preserves the author's declaration order.
                let same_edges = old.is_some_and(|node| {
                    let sorted = &node.prerequisites;
                    let declared = &doc.data.depends_on;
                    sorted == declared
                        || (sorted.len() == declared.len()
                            && declared.iter().all(|id| sorted.binary_search(id).is_ok()))
                });
                if !same_edges || self.store.status(&key)? != contract_status(doc.data.status) {
                    topology |= !same_edges;
                    units.push(doc);
                }
            }
        }
        let mut edits = Vec::with_capacity(units.len());
        let mut changes = Vec::with_capacity(units.len());
        for doc in units {
            let key = doc.data.id.to_string();
            let status = contract_status(doc.data.status).to_owned();
            if topology {
                edits.push(CandidateUnit {
                    id: key,
                    status,
                    depends_on: doc
                        .data
                        .depends_on
                        .iter()
                        .map(ToString::to_string)
                        .collect(),
                });
            } else {
                changes.push((key, status));
            }
        }
        timings.mapped = edits.len() + changes.len();
        timings.removed = removed.len();
        timings.mapping_ns = start.elapsed().as_nanos() as u64;
        let updated = !reset && (timings.mapped + timings.removed > 0);
        if updated || reset {
            let start = Instant::now();
            let (base, revision) = if topology {
                let receipt = self.store.apply(&edits, &removed)?;
                (receipt.base_revision, receipt.revision)
            } else {
                let statuses: Vec<_> = changes
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                let receipt = self.store.apply_statuses(&statuses)?;
                (receipt.base_revision, receipt.revision)
            };
            timings.store_commit = Some((base.as_u64(), revision.as_u64()));
            self.generation += 1;
            timings.update_ns = start.elapsed().as_nanos() as u64;
        }
        if topology || !changes.is_empty() || !touched.is_empty() {
            let start = Instant::now();
            let cache = self.graph.get_or_insert_with(CachedGraph::default);
            let mut changed = Vec::new();
            let order = vault.task_graph().order();
            if topology {
                // Every endpoint must be addressable until both directions
                // of every edge have been patched, including deleted sources.
                for &id in &inserted {
                    cache.positions.insert(id, cache.graph.nodes.len());
                    cache.graph.nodes.push(WorkUnitGraphNode {
                        id,
                        title: vault.work_unit(id).expect("validated unit").title.clone(),
                        prerequisites: Vec::new(),
                        dependents: Vec::new(),
                        status: vault.work_unit(id).unwrap().data.status,
                        blocked: false,
                    });
                }
                for &id in &deleted {
                    cache.rewire(id, Vec::new(), &mut changed)?;
                }
                for edit in edits {
                    let id = parse_id(&edit.id)?;
                    let next = self
                        .store
                        .prerequisites(&edit.id)?
                        .into_iter()
                        .map(parse_id)
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut declared = vault
                        .work_unit(id)
                        .expect("observed unit")
                        .data
                        .depends_on
                        .clone();
                    declared.sort_unstable();
                    if next != declared {
                        return Err(MerosGraphError::Mismatch(format!("edges differ for {id}")));
                    }
                    cache.rewire(id, next, &mut changed)?;
                    changes.push((edit.id, edit.status));
                }
            }
            for (id, status) in &mut changes {
                status.clear();
                status.push_str(self.store.status(id)?);
            }
            let flips = if topology {
                None
            } else {
                batch.blocked_changes.as_ref()
            };
            timings.blocked_rechecks =
                cache.patch(vault, &touched, &changes, flips, &mut changed)?;
            if topology && !reset {
                cache.reorder(order, &inserted, &deleted, &changed, &mut patch.rows)?;
            } else if !reset {
                patch.rows.changed = changed;
                patch.state_only = touched.is_empty();
            }
            timings.topology_rebuilt = reset;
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
                self.permute(order)?;
            }
        }
        patch
            .changed
            .extend(ids.iter().filter_map(|id| self.positions.get(id)));
        patch.finish();
        Ok(())
    }

    fn permute(&mut self, order: &[Id]) -> Result<(), MerosGraphError> {
        for (i, &id) in order.iter().enumerate() {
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
