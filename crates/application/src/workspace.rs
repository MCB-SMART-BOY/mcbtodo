//! One durable authority. Derived indexes advance independently on demand.
//! No consumer code executes inside a write or changes its receipt.
mod access;
use mcbtodo_domain::workspace::access::{Attribution, Caller};
mod indexes;
mod plans;
#[cfg(test)]
mod tests;
mod views;

use anyhow::{Context, Result, ensure};
use indexes::{Calendar, Readiness, Subscriber, Titles};
use mcbtodo_domain::{
    Id,
    workspace::{Change, Cursor, Receipt, RelationKind, Request, State, WorkItem, service::*},
};
use mcbtodo_vault::workspace::Publication;
pub use mcbtodo_vault::workspace::{Timings, Workspace};
use std::{collections::BTreeSet, time::Instant};

#[cfg(feature = "meros-graph")]
pub fn serve(
    workspace: Workspace,
    capacity: usize,
) -> Result<mcbtodo_meros_adapter::runtime::Runtime<Resident>> {
    let resident = Resident::new(workspace, capacity)?;
    Ok(mcbtodo_meros_adapter::runtime::Runtime::new(
        "workspace",
        capacity,
        move || resident,
    )?)
}

/// A single classification shared by all subscribers. Keep only the subsets
/// that need a new key. Current values come from the one authoritative State.
#[derive(Default)]
struct Impact {
    departures: Vec<(Id, Id)>,
    titles: Vec<Id>,
    calendar: Vec<Id>,
    readiness: Vec<Id>,
}

struct Patch {
    departures: Vec<(Id, Id)>,
    visibility: Vec<Id>,
    base: Cursor,
    batch: Batch,
    bytes: usize,
}

impl Impact {
    fn classify(receipt: &Receipt, fresh: &mut Publication) -> Self {
        let mut impact = Impact::default();
        // Before-images are emitted in exactly the order of replaced items.
        let mut old = fresh.replaced.iter().peekable();
        for change in &fresh.changes {
            match change {
                Change::RemovedItem(w) => {
                    old.next_if(|p| p.id == w.id);
                    impact.departures.push((w.home, w.id));
                    impact.titles.push(w.id);
                    impact.calendar.push(w.id);
                    impact.readiness.push(w.id);
                }
                Change::Item(w) => {
                    let prior = old.next_if(|p| p.id == w.id);
                    if let Some(before) = prior
                        && before.home != w.home
                    {
                        impact.departures.push((before.home, w.id));
                    }
                    if prior.as_ref().is_none_or(|p| p.title != w.title) {
                        impact.titles.push(w.id);
                    }
                    if prior.as_ref().is_none_or(|p| {
                        (p.due, p.block, p.inbox, p.status) != (w.due, w.block, w.inbox, w.status)
                    }) {
                        impact.calendar.push(w.id);
                    }
                    if prior.as_ref().is_none_or(|p| {
                        (p.status, p.inbox, p.due, &p.title) != (w.status, w.inbox, w.due, &w.title)
                    }) {
                        impact.readiness.push(w.id);
                    }
                }
                Change::Relation(r) | Change::RemovedRelation(r)
                    if r.kind == RelationKind::Requires =>
                {
                    impact.readiness.push(r.source)
                }
                _ => {}
            }
        }
        // The completion planner already determined exactly which direct
        // successors became ready. Do not walk the fan-out a second time.
        impact.readiness.extend_from_slice(&receipt.unlocked);
        impact.readiness.append(&mut fresh.reblocked);
        impact
    }
}

/// Meros versions are local to one owner. Verify the complete external cursor,
/// including the digest, even on a window hit. No feature means offline reads
/// from current facts and the durable journal only.
struct Window {
    bytes: usize,
    #[cfg(feature = "meros-graph")]
    log: mcbtodo_meros_adapter::ChangeWindow<u64, Patch>,
}

impl Window {
    fn new(_seq: u64, _capacity: usize) -> Self {
        Self {
            #[cfg(feature = "meros-graph")]
            log: mcbtodo_meros_adapter::ChangeWindow::new(_seq, _capacity),
            bytes: 0,
        }
    }

    fn len(&self) -> usize {
        #[cfg(feature = "meros-graph")]
        {
            self.log.len()
        }
        #[cfg(not(feature = "meros-graph"))]
        {
            0
        }
    }

    fn publish(&mut self, patch: Patch) {
        #[cfg(feature = "meros-graph")]
        {
            let seq = patch.batch.cursor.seq;
            // The same encoded bytes bound disk pages and the entire hot
            // suffix. On byte pressure keep the newest whole commit.
            let capacity = self.log.capacity();
            if capacity != 0 {
                if self.log.len() == capacity {
                    let oldest = self.log.version().saturating_sub(capacity as u64);
                    if let Some(evicted) = self.log.since(oldest).and_then(|mut rows| rows.next()) {
                        self.bytes -= evicted.value.bytes;
                    }
                }
                if self.bytes + patch.bytes > mcbtodo_domain::workspace::CHANGE_PAGE_BYTES {
                    *self = Self::new(patch.base.seq, capacity);
                }
                self.bytes += patch.bytes;
            }
            if self.log.publish(patch.base.seq, seq, patch).is_err() {
                // Decision is already durable. Invalidate the window, never
                // turn a projection gap into a rejected business command.
                *self = Self::new(seq, self.log.capacity());
            }
        }
        #[cfg(not(feature = "meros-graph"))]
        let _ = (patch.base, patch.bytes);
    }

    fn since<'a>(&'a self, base: &Cursor, head: &Cursor) -> Option<Vec<&'a Patch>> {
        if base == head {
            return Some(Vec::new());
        }
        #[cfg(feature = "meros-graph")]
        {
            let rows: Vec<_> = self.log.since(base.seq)?.map(|t| &t.value).collect();
            if rows.first()?.base == *base && &rows.last()?.batch.cursor == head {
                return Some(rows);
            }
        }
        None
    }
}

// A management credential and a current root grant are both required.
// The exact supporting grant in the receipt can also be a delegation parent.
struct Admission {
    actor: Attribution,
    management: bool,
}

pub struct Resident {
    admission: Option<Admission>,
    workspace: Workspace,
    window: Window,
    published: u64,
    memory_pages: u64,
    journal_pages: u64,
    titles: Subscriber<Titles>,
    readiness: Subscriber<Readiness>,
    calendar: Subscriber<Calendar>,
}

impl Resident {
    pub fn new(workspace: Workspace, capacity: usize) -> Result<Self> {
        ensure!(capacity <= 4096, "workspace change window too large");
        Ok(Self {
            admission: None,
            window: Window::new(workspace.head().seq, capacity),
            workspace,
            published: 0,
            memory_pages: 0,
            journal_pages: 0,
            titles: Subscriber::default(),
            readiness: Subscriber::default(),
            calendar: Subscriber::default(),
        })
    }

    /// After an ambiguous COMMIT the owner must stop and recover from disk.
    pub fn uncertain(&self) -> bool {
        self.workspace.uncertain()
    }

    pub fn submit(&mut self, req: &Request) -> Result<Receipt> {
        Ok(self.profile(req)?.0)
    }

    /// Time publication separately from the durable decision and the readers.
    pub fn profile(&mut self, req: &Request) -> Result<(Receipt, Timings, u128)> {
        let (receipt, fresh, timings) = self.workspace.decide_as(req, self.actor().cloned())?;
        let start = Instant::now();
        if let Some(mut fresh) = fresh {
            let visibility = receipt
                .unlocked
                .iter()
                .chain(&fresh.reblocked)
                .copied()
                .collect();
            let impact = Impact::classify(&receipt, &mut fresh);
            let base = &req.base;
            let head = &receipt.cursor;
            self.calendar.track(base, head, impact.calendar);
            self.titles.track(base, head, impact.titles);
            self.readiness.track(base, head, impact.readiness);
            self.window.publish(Patch {
                visibility,
                departures: impact.departures,
                base: base.clone(),
                batch: Batch::from_changes(head.clone(), fresh.changes),
                bytes: timings.write.change_bytes,
            });
            self.published += 1;
        }
        Ok((receipt, timings, start.elapsed().as_nanos()))
    }

    pub fn handle(&mut self, command: Command) -> Result<Reply> {
        self.handle_as(Caller::local("cli"), command)
    }
    fn dispatch(&mut self, scope: Option<Id>, command: Command) -> Result<Reply> {
        Ok(match command {
            Command::Admin(cmd) => self.admin(cmd)?,
            Command::Capabilities | Command::Whoami | Command::AdminAt { .. } => {
                unreachable!("already handled")
            }
            Command::ScopeMembers => {
                let scope = scope.unwrap_or(self.workspace.head().root);
                Reply::ScopeMembers {
                    cursor: self.workspace.head().clone(),
                    scope,
                    members: self.workspace.current()?.scope_members(scope),
                }
            }
            Command::Environment { timezone, date } => {
                let id = scope.unwrap_or(self.workspace.head().root);
                Reply::Environment(Box::new(self.environment(id, timezone.parse()?, date)?))
            }
            Command::Activity {
                timezone,
                start,
                through,
            } => {
                let home = scope.unwrap_or(self.workspace.head().root);
                Reply::Activity(Box::new(self.activity(
                    home,
                    timezone.parse()?,
                    start,
                    through,
                )?))
            }
            Command::Manage {
                request_id,
                base,
                edit,
            } => {
                use mcbtodo_domain::workspace::Action::*;
                let actions = match edit {
                    Management::Batch(actions) => {
                        if !actions.iter().all(|a| {
                            matches!(
                                a,
                                Scope { .. }
                                    | Project { .. }
                                    | Collect { .. }
                                    | Remove { .. }
                                    | Move { .. }
                                    | Put { .. }
                                    | Link { .. }
                            )
                        }) {
                            return Err(FailureCode::InvalidRequest)
                                .context("expected structural scope edits");
                        }
                        actions
                    }
                    Management::RenameScope { id, name } => vec![RenameScope { id, name }],
                    Management::Unlink { id } => vec![Unlink { id }],
                    Management::FromResource {
                        resource,
                        revision,
                        title,
                        item,
                    } => {
                        let home = scope.unwrap_or(self.workspace.head().root);
                        // A stale base can only replay an identical durable receipt.
                        // Check current facts only for a fresh request, and include
                        // the selected revision in the deterministic request identity.
                        if &base == self.workspace.head()
                            && !self
                                .workspace
                                .current()?
                                .resource(resource)
                                .is_some_and(|doc| {
                                    doc.home == home
                                        && doc.media == "text/markdown"
                                        && doc.revision == revision
                                })
                        {
                            return Err(FailureCode::Conflict)
                                .context("expected the current Markdown revision in this scope");
                        }
                        vec![
                            Add {
                                id: item,
                                home,
                                title,
                                requires: vec![],
                            },
                            Link {
                                id: Id::new_v5(&item, revision.as_bytes()),
                                item,
                                resource,
                            },
                        ]
                    }
                };
                Reply::Receipt(self.submit(&Request {
                    request_id,
                    base,
                    actions,
                })?)
            }
            Command::ScopeNotes => {
                let id = scope.unwrap_or(self.workspace.head().root);
                Reply::ScopeNotes(Box::new(self.scope_notes(id)?))
            }
            Command::Scoped { .. } => anyhow::bail!("cannot nest scope operations"),
            Command::Scopes { on } => {
                let mut rows = self.directory()?;
                if let Some(day) = on {
                    rows.retain(|s| s.project.is_some_and(|project| project.on(day)));
                }
                Reply::Scopes(rows)
            }
            Command::Work(req) => {
                let scope = scope.unwrap_or(self.workspace.head().root);
                self.check_scope(scope, &req)?;
                Reply::Receipt(self.submit(&req)?)
            }
            Command::Daily {
                request,
                timezone,
                preview,
                confirm,
            } => self.daily(
                scope,
                request,
                timezone
                    .parse()
                    .map_err(|_| FailureCode::InvalidRequest)
                    .context("invalid timezone")?,
                preview,
                confirm,
            )?,
            Command::Apply(req) => {
                ensure!(
                    !req.actions.iter().any(|a| matches!(
                        a,
                        mcbtodo_domain::workspace::Action::RecordPlan { .. }
                            | mcbtodo_domain::workspace::Action::Access { .. }
                            | mcbtodo_domain::workspace::Action::RenameScope { .. }
                            | mcbtodo_domain::workspace::Action::Unlink { .. }
                    )),
                    "use a reviewed plan or a management command"
                );
                Reply::Receipt(self.submit(&req)?)
            }
            Command::Plan { timezone, request } => {
                Reply::Plan(self.planning_in(scope, timezone.parse()?, request)?)
            }
            Command::Board {
                calendar,
                timezone,
                date,
                since,
            } => Reply::Board(Box::new(self.board_projection(
                scope,
                timezone.parse()?,
                date,
                since,
                calendar,
            )?)),
            Command::Head => Reply::Head(self.workspace.head().clone()),
            Command::Show => Reply::Show(
                self.workspace
                    .current()?
                    .public_snapshot(self.workspace.head().clone()),
            ),
            Command::Receipt { request_id } => Reply::Receipt(
                self.workspace
                    .receipt(request_id)?
                    .filter(|r| {
                        !self.restricted()
                            || r.actor
                                .as_ref()
                                .zip(self.actor())
                                .is_some_and(|(old, current)| old.same_session(current))
                    })
                    .context(FailureCode::ReceiptUnavailable)
                    .context("request has no local receipt")?,
            ),
            Command::Resource { id } => Reply::Resource {
                cursor: self.workspace.head().clone(),
                resource: self.workspace.resource(id)?,
            },
            Command::Read { id, revision } => {
                Reply::Read(String::from_utf8(self.workspace.read(id, revision)?)?)
            }
            Command::Changes { base, limit } => Reply::Changes(self.changes(base, limit)?),
            Command::Status => Reply::Status(self.status()?),
            Command::Resolve { targets } => {
                let strict = self.restricted();
                let state = self.workspace.current()?;
                let head = self.workspace.head();
                let items = self
                    .titles
                    .resolve(&targets, scope, state, head, strict)?
                    .into_iter()
                    .cloned()
                    .collect();
                Reply::Resolved {
                    cursor: head.clone(),
                    items,
                }
            }
            Command::Query {
                query,
                timezone,
                date,
                limit,
            } => Reply::View(self.query_in(scope, query, timezone.parse()?, date, limit)?),
        })
    }

    fn owns_receipt(&self, receipt: &Receipt) -> bool {
        receipt
            .actor
            .as_ref()
            .zip(self.actor())
            .is_some_and(|(old, current)| {
                if self.restricted() {
                    old.same_session(current)
                } else {
                    old.user == current.user && old.scope == current.scope
                }
            })
    }

    fn check_scope(&self, scope: Id, request: &Request) -> Result<()> {
        use mcbtodo_domain::workspace::Action::*;
        let state = self.workspace.current()?;
        let added = request
            .actions
            .iter()
            .filter_map(|a| match a {
                Add { id, .. } => Some(*id),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let included =
            |id: &Id| added.contains(id) || state.visible(Some(scope), *id, self.restricted());
        for action in &request.actions {
            let allowed = match action {
                Add { home, requires, .. } => *home == scope && requires.iter().all(included),
                // A collection is not a user directory or an assignment boundary.
                Assign { id, .. } => state.visible(Some(scope), *id, true),
                Run { update } => state.visible(Some(scope), update.item(), true),
                Edit { id, .. } | Due { id, .. } | Schedule { id, .. } | Inbox { id, .. } => {
                    included(id)
                }
                Require {
                    id, prerequisite, ..
                } => included(id) && included(prerequisite),
                Done { items } | Reopen { items } => items.iter().all(included),
                Undo { commit } => {
                    request.actions.len() == 1
                        && self.workspace.by_commit(*commit)?.is_some_and(|r| {
                            self.owns_receipt(&r)
                                && match r.effect {
                                    Some(mcbtodo_domain::workspace::access::Effect::Direct {
                                        item,
                                        previous,
                                        ..
                                    }) => {
                                        included(&item)
                                            && match previous {
                                                mcbtodo_domain::workspace::Previous::Absent {
                                                    dependencies,
                                                    ..
                                                } => {
                                                    dependencies.iter().all(|(id, _)| included(id))
                                                }
                                                _ => true,
                                            }
                                    }
                                    _ => {
                                        !r.completed.is_empty() && r.completed.iter().all(included)
                                    }
                                }
                        })
                }
                _ => false,
            };
            if !allowed {
                return Err(FailureCode::PermissionDenied)
                    .context("operation or target outside scope");
            }
            // Replay keeps the original decision and still checks identity,
            // scope and current write rights. Only a fresh request makes a
            // new role decision (the original assignment may have changed).
            if matches!(action, Assign { .. } | Run { .. })
                && &request.base == self.workspace.head()
                && let Some(actor) = self.actor()
                && !state.may_record_execution(actor.user, !self.restricted(), action)
            {
                return Err(FailureCode::PermissionDenied)
                    .context("execution role or permission denied");
            }
        }
        Ok(())
    }

    pub fn changes(&mut self, base: Cursor, limit: usize) -> Result<Page> {
        ensure!(
            (1..=128).contains(&limit),
            "expected 1 to 128 commits per page"
        );
        let head = self.workspace.head().clone();
        let batches = if let Some(rows) = self.window.since(&base, &head) {
            self.workspace.current()?;
            self.memory_pages += 1;
            rows.into_iter()
                .take(limit)
                .map(|p| p.batch.clone())
                .collect()
        } else {
            let rows = self
                .workspace
                .changes_since(&base, limit)?
                .context("unknown workspace cursor, reconcile history before continuing")?;
            self.journal_pages += 1;
            rows.into_iter()
                .map(|(cursor, changes)| Batch::from_changes(cursor, changes))
                .collect()
        };
        Ok(Page {
            base,
            head,
            batches,
        })
    }

    pub fn status(&self) -> Result<Status> {
        self.workspace.current()?;
        Ok(Status {
            head: self.workspace.head().clone(),
            published: self.published,
            window: self.window.len(),
            window_bytes: self.window.bytes,
            memory_pages: self.memory_pages,
            journal_pages: self.journal_pages,
            titles: self.titles.progress.clone(),
            readiness: self.readiness.progress.clone(),
            calendar: self.calendar.progress.clone(),
        })
    }
}
