//! Plans are durable decisions on the same journal as work. A proof identifies
//! the preview's inputs. It is public, and conveys no authority to its holder.
use super::*;
use anyhow::bail;
use chrono_tz::Tz;
use mcbtodo_domain::{
    Edit,
    edit::parse_block,
    planning::*,
    time::DateTimeSpan,
    workspace::{Proposal, TimeBlock},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

mod segments;

struct Preview {
    plan: DayPlan,
    actions: Vec<Action>,
    inverse: Vec<Action>,
}

// Draft-local names are references, never authority to choose an object's
// identity or home. A proposal has no live work until its decision commits.
fn visible_row(row: &PlanRow, status: PlanStatus, visible: impl Fn(Id) -> bool) -> bool {
    match &row.edit {
        Edit::Create { requires, .. } => {
            (status != PlanStatus::Applied || !row.selected || visible(row.id))
                && requires
                    .iter()
                    .all(|key| key.starts_with('@') || key.parse().is_ok_and(&visible))
        }
        Edit::Dependency { prerequisite, .. } => {
            visible(row.id) && prerequisite.parse().is_ok_and(visible)
        }
        _ => visible(row.id),
    }
}

fn target(edit: &mut Edit) -> Result<(&mut String, &mut Option<String>)> {
    match edit {
        Edit::Due {
            target, revision, ..
        }
        | Edit::Rename {
            target, revision, ..
        }
        | Edit::Dependency {
            target, revision, ..
        }
        | Edit::Schedule {
            target, revision, ..
        }
        | Edit::Unschedule {
            target, revision, ..
        } => Ok((target, revision)),
        _ => bail!("plans support title, deadline, block and dependency edits"),
    }
}

fn block(s: DateTimeSpan) -> TimeBlock {
    TimeBlock {
        start: s.start_utc(),
        end: s.end_utc(),
    }
}

fn interval(b: Option<TimeBlock>, zone: Tz) -> String {
    let Some(b) = b else { return "—".into() };
    let (start, end) = (b.start.with_timezone(&zone), b.end.with_timezone(&zone));
    if start.date_naive() == end.date_naive()
        && start.offset() == end.offset()
        && b.start.timestamp().rem_euclid(60) == 0
        && b.end.timestamp().rem_euclid(60) == 0
        && b.start.timestamp_subsec_nanos() == 0
        && b.end.timestamp_subsec_nanos() == 0
    {
        format!("{}–{}", start.format("%F %H:%M"), end.format("%H:%M %:z"))
    } else {
        format!("{} – {}", start.to_rfc3339(), end.to_rfc3339())
    }
}

impl Resident {
    pub(super) fn daily(
        &mut self,
        scope: Option<Id>,
        request: Request,
        zone: Tz,
        preview_only: bool,
        confirm: Option<String>,
    ) -> Result<Reply> {
        let head = self.workspace.head();
        let undo = self.check_work(scope, &request)?;
        let scoped = scope.is_some();
        let scope = scope.unwrap_or(head.root);
        let actions = request.actions.as_slice();
        let mut filing = false;
        let slot = match actions {
            [Action::Schedule { id, block }] => block.map(|b| (*id, b)),
            // The two edits target a single inbox entry. The domain validates
            // the resulting work as one revision, after both fields change.
            [
                Action::Inbox { id, present: false },
                Action::Schedule {
                    id: other,
                    block: Some(block),
                },
            ] if scoped
                && id == other
                && self
                    .workspace
                    .current()?
                    .item(*id)
                    .is_some_and(|item| item.inbox) =>
            {
                filing = true;
                Some((*id, *block))
            }
            [Action::Undo { .. }] => match undo.as_ref().and_then(|r| r.effect.as_ref()) {
                Some(Effect::Direct {
                    item,
                    previous: Previous::Block(Some(b)),
                    ..
                }) => Some((*item, *b)),
                _ => None,
            },
            [
                Action::Add { id, .. },
                Action::Inbox {
                    id: other,
                    present: true,
                },
            ] if id == other => None,
            [
                Action::Add { .. }
                | Action::Segments { .. }
                | Action::Edit { .. }
                | Action::Due { .. }
                | Action::Inbox { .. }
                | Action::Require { .. }
                | Action::Done { .. }
                | Action::Reopen { .. },
            ] => None,
            _ => {
                return Err(FailureCode::InvalidRequest)
                    .context("use a shared plan for multiple edits");
            }
        };
        let state = self.workspace.current()?;
        let mut changes = vec![];
        let mut collisions = vec![];
        let mut schedule = None;
        if let Some((id, block)) = slot {
            let item = state.item(id).context("expected visible work")?;
            // The calendar is advisory. A direct write still goes through
            // submit's authorization, revision and domain checks.
            if item.block != Some(block) && (preview_only || confirm.is_some()) {
                let strict = self.restricted();
                let calendar = self.calendar.catch_up(state, head)?;
                collisions = conflicts(
                    state,
                    calendar,
                    &[Action::Schedule {
                        id,
                        block: Some(block),
                    }],
                    zone,
                    scope,
                    strict,
                    &[],
                )
                .0;
                if filing {
                    changes.push(format!("{} ({id}): inbox true → false", item.title));
                }
                changes.push(format!(
                    "{} ({id}): {} → {}",
                    item.title,
                    interval(item.block, zone),
                    interval(Some(block), zone)
                ));
                // A single shared schedule draft cannot represent filing.
                if !filing {
                    schedule = Some(Edit::Schedule {
                        target: id.to_string(),
                        revision: Some(head.digest.clone()),
                        start: block.start.with_timezone(&zone).to_rfc3339(),
                        end: block.end.with_timezone(&zone).to_rfc3339(),
                        replace: item
                            .block
                            .map(|old| DateTimeSpan::from_utc(old.start, old.end, zone))
                            .transpose()?,
                        preview: false,
                    });
                }
            }
        }
        let batch = match actions {
            [Action::Done { items }] | [Action::Reopen { items }] if items.len() > 1 => true,
            [Action::Undo { .. }] => undo.as_ref().is_some_and(|r| r.completed.len() > 1),
            _ => false,
        };
        if preview_only || confirm.is_some() || batch {
            // A no-op decision keeps the cursor. Do not replace its receipt
            // with a new review. Normal direct submissions look up the key
            // only once, in the durable writer.
            if !preview_only && self.workspace.receipt(request.request_id)?.is_some() {
                return self.submit(&request).map(Reply::Receipt);
            }
            let preview = state
                .plan(&request, &BTreeMap::new(), undo.as_ref(), 0)
                .map_err(|e| anyhow::Error::new(FailureCode::InvalidRequest).context(e))?;
            if changes.is_empty() {
                for change in preview.changes() {
                    use mcbtodo_domain::workspace::Change;
                    match change {
                        Change::Relation(r) | Change::RemovedRelation(r)
                            if r.kind == RelationKind::Requires =>
                        {
                            let verb = if matches!(change, Change::Relation(_)) {
                                "requires"
                            } else {
                                "no longer requires"
                            };
                            changes.push(format!("{} {verb} {}", r.source, r.target));
                        }
                        Change::Item(w) if preview.receipt().created.contains(&w.id) => {
                            let kind = if w.inbox { "create in inbox" } else { "create" };
                            changes.push(format!("{} ({}): {kind}", w.title, w.id));
                        }
                        Change::Item(w) if preview.receipt().events.is_empty() => {
                            let old = state.item(w.id).context("expected visible work")?;
                            let diff = if old.title != w.title {
                                format!("{} → {}", old.title, w.title)
                            } else if old.due != w.due {
                                let date = |value: Option<chrono::NaiveDate>| {
                                    value.map_or_else(|| "—".into(), |day| day.to_string())
                                };
                                format!("due {} → {}", date(old.due), date(w.due))
                            } else if old.blocks().ne(w.blocks()) {
                                let strict = self.restricted();
                                let calendar = self.calendar.catch_up(state, head)?;
                                let blocks = w.blocks().collect();
                                collisions = conflicts(
                                    state,
                                    calendar,
                                    &[Action::Segments { id: w.id, blocks }],
                                    zone,
                                    scope,
                                    strict,
                                    &[],
                                )
                                .0;
                                let show = |item: &mcbtodo_domain::workspace::WorkItem| {
                                    if item.block.is_none() {
                                        interval(None, zone)
                                    } else {
                                        item.blocks()
                                            .map(|b| interval(Some(b), zone))
                                            .collect::<Vec<_>>()
                                            .join(" · ")
                                    }
                                };
                                format!("{} → {}", show(old), show(w))
                            } else if old.inbox != w.inbox {
                                format!("inbox {} → {}", old.inbox, w.inbox)
                            } else {
                                continue;
                            };
                            changes.push(format!("{} ({}): {diff}", old.title, w.id));
                        }
                        Change::RemovedItem(w) => {
                            changes.push(format!("{} ({}): withdraw", w.title, w.id))
                        }
                        _ => {}
                    }
                }
            }
            for event in &preview.receipt().events {
                let w = state.item(event.item).context("expected visible work")?;
                changes.push(format!(
                    "{} ({}): {:?} → {:?}",
                    w.title, w.id, event.before_status, event.status
                ));
            }
            if changes.is_empty()
                && let [
                    Action::Require {
                        id,
                        prerequisite,
                        present,
                    },
                ] = actions
            {
                let verb = if *present {
                    "requires"
                } else {
                    "does not require"
                };
                changes.push(format!("{id} {verb} {prerequisite} (unchanged)"));
            }
            let digest = hex::encode(Sha256::digest(serde_json::to_vec(&(
                request.request_id,
                head,
                scope,
                self.actor(),
                actions,
                zone.name(),
                &changes,
                &collisions,
            ))?));
            let proof = format!("{}.{digest}", request.request_id);
            if preview_only || confirm.as_deref() != Some(&proof) {
                return Ok(Reply::Review(Box::new(DailyReview {
                    request_id: request.request_id,
                    base: request.base,
                    changes,
                    conflicts: collisions,
                    proof,
                    schedule,
                })));
            }
            if let Some(actor) = self.actor()
                && self.restricted()
                && batch
            {
                use mcbtodo_domain::workspace::access::Right;
                if !state
                    .available_grants(actor.user, scope)
                    .any(|g| g.rights.contains(&Right::Decide))
                {
                    return Err(FailureCode::PermissionDenied).with_context(|| format!(
                        "permission denied: confirming a batch requires decide in scope {scope}. Ask a User with decide to review the change"
                    ));
                }
            }
        }
        self.submit(&request).map(Reply::Receipt)
    }

    fn may_read_notes(&self, state: &State, scope: Id) -> bool {
        use mcbtodo_domain::workspace::access::Right;
        !self.restricted()
            || self.actor().is_some_and(|actor| {
                state
                    .available_grants(actor.user, scope)
                    .any(|g| g.rights.contains(&Right::Notes))
            })
    }

    pub(super) fn can_view_plan(&self, state: &State, p: &Proposal) -> bool {
        if !self.restricted() {
            return true;
        }
        if p.plan.basis.is_some() && !self.may_read_notes(state, p.scope) {
            return false;
        }
        let visible = |id| state.visible(Some(p.scope), id, true);
        p.plan.rows.iter().all(|r| {
            (p.plan.status != PlanStatus::Draft && !r.selected)
                || visible_row(r, p.plan.status, visible)
        })
    }
    pub(super) fn summaries(&self, scope: Option<Id>) -> Result<Vec<PlanSummary>> {
        let state = self.workspace.current()?;
        let mut all = state
            .proposals()
            .filter(|p| {
                p.scope == scope.unwrap_or(self.workspace.head().root)
                    && self.can_view_plan(state, p)
            })
            .collect::<Vec<_>>();
        all.sort_unstable_by_key(|p| std::cmp::Reverse(p.seq));
        Ok(all
            .into_iter()
            .map(|p| p.plan.workspace_summary())
            .collect())
    }

    fn inspect(&mut self, scope: Id, id: Id) -> Result<(&Proposal, Preview)> {
        let state = self.workspace.current()?;
        let record = state
            .proposal(id)
            .filter(|p| p.scope == scope && self.can_view_plan(state, p))
            .context(FailureCode::InvalidRequest)
            .context("unknown plan in scope")?;
        for row in &record.plan.rows {
            if record.plan.status != PlanStatus::Draft && !row.selected {
                continue;
            }
            if !visible_row(row, record.plan.status, |id| {
                state.includes(Some(scope), id)
            }) {
                // Keep the historical diff readable without following a moved
                // target, and let clients continue to advance their board cursor.
                let mut plan = record.plan.clone();
                plan.conflicts.clear();
                plan.issues = vec!["工作或前置项已移出当前范围，请重新拟定计划。".into()];
                plan.proof = hex::encode(Sha256::digest(serde_json::to_vec(&(
                    self.workspace.head().root,
                    self.workspace.head().epoch,
                    scope,
                    record.seq,
                    id,
                    "outside",
                ))?));
                return Ok((
                    record,
                    Preview {
                        plan,
                        actions: vec![],
                        inverse: vec![],
                    },
                ));
            }
        }
        let preview = Self::preview(
            state,
            self.workspace.head(),
            self.restricted(),
            &mut self.calendar,
            record,
        )?;
        Ok((record, preview))
    }

    pub fn planning(&mut self, zone: Tz, request: PlanRequest) -> Result<PlanResponse> {
        self.planning_in(None, zone, request)
    }
    pub(super) fn planning_in(
        &mut self,
        scope: Option<Id>,
        zone: Tz,
        request: PlanRequest,
    ) -> Result<PlanResponse> {
        let scope = scope.unwrap_or(self.workspace.head().root);
        let author_zone = match &request {
            PlanRequest::Apply { id, .. }
            | PlanRequest::Undo { id, .. }
            | PlanRequest::Show { id } => self
                .workspace
                .current()?
                .proposal(*id)
                .map(|r| r.timezone.parse::<Tz>())
                .transpose()?,
            _ => None,
        };
        let mut decision = match request {
            PlanRequest::List => return Ok(PlanResponse::Plans(self.summaries(Some(scope))?)),
            PlanRequest::Workbench { .. } => bail!("use the workspace board"),
            PlanRequest::Show { id } => self.inspect(scope, id)?.1.plan,
            draft @ (PlanRequest::Draft { .. } | PlanRequest::DraftFromNotes { .. }) => {
                let (source, edits, basis) = match draft {
                    PlanRequest::Draft { source, edits } => (source, edits, None),
                    PlanRequest::DraftFromNotes {
                        source,
                        edits,
                        basis,
                    } => (source, edits, Some(basis)),
                    _ => unreachable!(),
                };
                if source.trim().is_empty()
                    || source.len() > 128
                    || source.chars().any(char::is_control)
                {
                    return Err(FailureCode::InvalidRequest).context("invalid plan source");
                }
                self.draft(
                    scope,
                    zone,
                    Id::new_v4(),
                    source,
                    basis,
                    edits
                        .into_iter()
                        .map(|edit| PlanChoice {
                            edit,
                            selected: true,
                        })
                        .collect(),
                )?
            }
            PlanRequest::Revise { id, proof, rows } => {
                let (record, preview) = self.inspect(scope, id)?;
                if record.plan.status != PlanStatus::Draft {
                    return Err(FailureCode::Conflict).context("only drafts can be revised");
                }
                if record.timezone != zone.name() {
                    return Err(FailureCode::InvalidRequest)
                        .with_context(|| format!("revise this plan in {}", record.timezone));
                }
                if preview.plan.proof != proof {
                    return Err(FailureCode::Conflict)
                        .context("stale plan proof. Review the new differences");
                }
                let source = record.plan.source.clone();
                let basis = record.plan.basis.clone();
                self.draft(scope, zone, id, source, basis, rows)?
            }
            PlanRequest::Apply { id, proof } => {
                self.decide(scope, id, proof, PlanStatus::Applied)?
            }
            PlanRequest::Undo { id, proof } => self.decide(scope, id, proof, PlanStatus::Undone)?,
        };
        // An omitted row can later leave this scope. Keep the stored
        // decision intact for replay without exposing the lost context.
        if self.restricted() && decision.status != PlanStatus::Draft {
            let state = self.workspace.current()?;
            decision.rows.retain(|row| {
                row.selected
                    || visible_row(row, decision.status, |id| {
                        state.visible(Some(scope), id, true)
                    })
            });
        }
        if decision.status != PlanStatus::Draft
            && let Some(zone) = author_zone
        {
            segments::qualify_decision(&mut decision, zone);
        }
        Ok(PlanResponse::Plan(Box::new(decision)))
    }

    fn save_proposal(&mut self, mut actions: Vec<Action>, record: Proposal) -> Result<()> {
        actions.push(Action::RecordPlan {
            record: Box::new(record),
        });
        self.submit(&Request {
            request_id: Id::new_v4(),
            base: self.workspace.head().clone(),
            actions,
        })?;
        Ok(())
    }

    fn draft(
        &mut self,
        scope: Id,
        zone: Tz,
        id: Id,
        source: String,
        basis: Option<Box<PlanBasis>>,
        choices: Vec<PlanChoice>,
    ) -> Result<DayPlan> {
        if !(1..=MAX_PLAN_ROWS).contains(&choices.len()) {
            return Err(FailureCode::InvalidRequest)
                .with_context(|| format!("expected 1 to {MAX_PLAN_ROWS} edits"));
        }
        if serde_json::to_vec(&choices)?.len() > 65536 {
            return Err(FailureCode::InvalidRequest).context("plan exceeds 64 KiB");
        }
        let state = self.workspace.current()?;
        let head = self.workspace.head();
        let strict = self.restricted();
        if let Some(bound) = &basis {
            if !self.may_read_notes(state, scope) {
                return Err(FailureCode::PermissionDenied).context("请先取得范围资料读取权限");
            }
            if state.note_basis(scope).as_ref() != Some(bound) {
                return Err(FailureCode::Conflict).context("范围资料已变化，请重新阅读并起草计划");
            }
        }
        let mut resolve = |s: &mut String| -> Result<Id> {
            let id =
                self.titles
                    .resolve(std::slice::from_ref(s), Some(scope), state, head, strict)?[0]
                    .id;
            *s = id.to_string();
            Ok(id)
        };
        let mut rows = Vec::with_capacity(choices.len());
        let mut keys = BTreeSet::new();
        for PlanChoice { selected, mut edit } in choices {
            let id = if let Edit::Create {
                key,
                title,
                requires,
            } = &mut edit
            {
                ensure!(
                    (1..=48).contains(&key.len())
                        && key
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
                    "expected a local key of 1–48 letters, digits, _ or -"
                );
                ensure!(keys.insert(key.clone()), "duplicate local key @{key}");
                ensure!(
                    !title.trim().is_empty()
                        && title.len() <= 4096
                        && !title.chars().any(char::is_control),
                    "expected a single-line title up to 4096 bytes"
                );
                for dep in requires {
                    if !dep.starts_with('@') {
                        dep.parse::<Id>()
                            .context("expected a prerequisite UUID or @key")?;
                        resolve(dep)?;
                    }
                }
                state
                    .proposal(id)
                    .and_then(|prev| {
                        prev.plan.rows.iter().find_map(|r| {
                            matches!(&r.edit, Edit::Create {key: old, ..} if old == key)
                                .then_some(r.id)
                        })
                    })
                    .unwrap_or_else(Id::new_v4)
            } else {
                let (key, rev) = target(&mut edit)?;
                if rev.take().is_some_and(|v| v != head.digest) {
                    return Err(FailureCode::Conflict)
                        .context("stale expected_revision. Refresh workspace");
                }
                let id = resolve(key)?;
                if let Edit::Dependency { prerequisite, .. } = &mut edit {
                    resolve(prerequisite)?;
                }
                id
            };
            rows.push(PlanRow {
                id,
                selected,
                edit,
                title: String::new(),
                before: String::new(),
                after: String::new(),
            });
        }
        let mut record = Proposal {
            scope,
            seq: head.seq + 1,
            timezone: zone.name().into(),
            plan: DayPlan {
                basis,
                id,
                source,
                status: PlanStatus::Draft,
                proof: String::new(),
                rows,
                conflicts: vec![],
                issues: vec![],
            },
            undo: vec![],
            revisions: BTreeMap::new(),
            edges: vec![],
            approved: None,
        };
        let plan = Self::preview(state, head, strict, &mut self.calendar, &record)?.plan;
        record.plan = plan.clone();
        self.save_proposal(vec![], record)?;
        Ok(plan)
    }

    fn decide(&mut self, scope: Id, id: Id, proof: String, status: PlanStatus) -> Result<DayPlan> {
        let (record, preview) = self.inspect(scope, id)?;
        if record.plan.status == status && record.approved.as_deref() == Some(&proof) {
            return Ok(preview.plan);
        }
        if !matches!(
            (record.plan.status, status),
            (PlanStatus::Draft, PlanStatus::Applied) | (PlanStatus::Applied, PlanStatus::Undone)
        ) {
            return Err(FailureCode::Conflict).context("plan already decided");
        }
        let Preview {
            mut plan,
            actions,
            inverse,
        } = preview;
        let mut record = record.clone();
        if plan.proof != proof {
            return Err(FailureCode::Conflict)
                .context("stale plan proof. Review the new differences");
        }
        if !plan.issues.is_empty() {
            return Err(FailureCode::Conflict)
                .with_context(|| format!("cannot decide plan: {}", plan.issues.join(", ")));
        }
        plan.proof.clear();
        plan.conflicts.clear();
        plan.status = status;
        record.plan = plan;
        record.seq = self.workspace.head().seq + 1;
        record.approved = Some(proof);
        record.undo = inverse;
        // This read is advisory. Never report a rejected operation after
        // SQLite has accepted the decision, even if a consumer cannot catch up.
        let mut saved = record.plan.clone();
        self.save_proposal(actions, record)?;
        Ok(match self.inspect(scope, id) {
            Ok((_, preview)) => preview.plan,
            Err(error) => {
                saved.issues.push(format!(
                    "Decision saved. Reopen before the next review: {error}"
                ));
                saved
            }
        })
    }

    fn preview(
        state: &State,
        head: &Cursor,
        strict: bool,
        calendar: &mut Subscriber<Calendar>,
        record: &Proposal,
    ) -> Result<Preview> {
        let zone: Tz = record.timezone.parse()?;
        let mut plan = record.plan.clone();
        plan.proof.clear();
        plan.issues.clear();
        plan.conflicts.clear();
        let mut actions = Vec::new();
        let mut inverse = Vec::new();
        let mut inputs = BTreeMap::new();
        let mut edges = Vec::new();
        // Both proofs cover the revisions and relation identities read now.
        // The domain checks the stored after-images for preview and commit.
        let mut item = |id| -> Result<&WorkItem> {
            let work = state.item(id).context("missing plan item")?;
            inputs.insert(id, work.rev);
            Ok(work)
        };
        let mut dependency = |id, prerequisite| {
            let edge = state.requirement(id, prerequisite);
            edges.push((id, prerequisite, edge));
            edge
        };
        let mut fields = BTreeSet::new();
        let mut schedules = segments::Schedules::default();
        let mut overlaps = Vec::new();
        if plan.status == PlanStatus::Draft {
            let local: BTreeMap<_, _> = plan
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| {
                    if let Edit::Create { key, .. } = &r.edit {
                        Some((format!("@{key}"), (i + 1, r.id, r.selected)))
                    } else {
                        None
                    }
                })
                .collect();
            for (i, row) in plan.rows.iter_mut().enumerate() {
                let id = row.id;
                if let Edit::Create {
                    key,
                    title,
                    requires,
                } = &row.edit
                {
                    row.title = format!("@{key} · {title}");
                    row.before = "—".into();
                    let mut dependencies = Vec::new();
                    let mut blocked = false;
                    let mut labels = Vec::new();
                    for dep in requires {
                        if dep.starts_with('@') {
                            let &(number, prerequisite, selected) =
                                local.get(dep).with_context(|| {
                                    format!("row {} · unknown prerequisite {dep}", i + 1)
                                })?;
                            if row.selected && !selected {
                                plan.issues.push(format!(
                                    "第 {} 行需要第 {number} 行 {dep}，请同时选中或修改依赖",
                                    i + 1
                                ));
                            }
                            blocked = true;
                            labels.push(dep.clone());
                            dependencies.push(prerequisite);
                        } else {
                            let prerequisite = dep.parse()?;
                            let w = item(prerequisite)?;
                            blocked |= w.status != mcbtodo_domain::WorkItemStatus::Completed;
                            labels.push(format!("{} ({})", w.title, w.id));
                            dependencies.push(prerequisite);
                        }
                    }
                    row.after = if blocked {
                        "新建 · 等待前置"
                    } else {
                        "新建 · 就绪"
                    }
                    .into();
                    if !labels.is_empty() {
                        row.after
                            .push_str(&format!(" · 依赖 {}", labels.join("、")));
                    }
                    if row.selected {
                        actions.push(Action::Add {
                            id,
                            home: record.scope,
                            title: title.clone(),
                            requires: dependencies,
                        });
                    }
                    continue;
                }
                let w = item(id)?;
                row.title.clone_from(&w.title);
                let mut issue = |why: &str| {
                    if row.selected {
                        plan.issues.push(format!("{} · {why}", i + 1))
                    }
                };
                let (field, key, action, undo) = match &row.edit {
                    Edit::Due { date, .. } => {
                        row.before = w.due.map_or_else(|| "—".into(), |d| d.to_string());
                        row.after = date.map_or_else(|| "—".into(), |d| d.to_string());
                        (
                            "date",
                            None,
                            Action::Due { id, due: *date },
                            Action::Due { id, due: w.due },
                        )
                    }
                    Edit::Rename { title, .. } => {
                        row.before.clone_from(&w.title);
                        row.after.clone_from(title);
                        (
                            "title",
                            None,
                            Action::Edit {
                                id,
                                title: title.clone(),
                            },
                            Action::Edit {
                                id,
                                title: w.title.clone(),
                            },
                        )
                    }
                    Edit::Schedule { .. } | Edit::Unschedule { .. } => {
                        schedules.stage(row, i + 1, w, zone, &mut plan.issues)?;
                        continue;
                    }
                    Edit::Dependency {
                        prerequisite, add, ..
                    } => {
                        let p = prerequisite.parse()?;
                        let prior = dependency(id, p);
                        let other = item(p)?;
                        let label = |yes: bool| {
                            if yes {
                                format!("requires {}", other.title)
                            } else {
                                "—".into()
                            }
                        };
                        row.before = label(prior.is_some());
                        row.after = label(*add);
                        (
                            "dependency",
                            Some(p),
                            Action::Require {
                                id,
                                prerequisite: p,
                                present: *add,
                            },
                            Action::Require {
                                id,
                                prerequisite: p,
                                present: prior.is_some(),
                            },
                        )
                    }
                    _ => bail!("unsupported plan row"),
                };
                if row.selected {
                    if !fields.insert((id, field, key)) {
                        issue("multiple selections for the same field")
                    }
                    if action == undo {
                        issue("no change")
                    }
                    actions.push(action);
                    inverse.push(undo);
                }
            }
            schedules.finish(&mut actions, &mut inverse);
        } else if plan.status == PlanStatus::Applied {
            actions.clone_from(&record.undo);
            for &id in record.revisions.keys() {
                item(id)?;
            }
            for &(id, p, _) in &record.edges {
                dependency(id, p);
            }
        }
        if plan.status != PlanStatus::Undone {
            if actions.is_empty() && plan.status == PlanStatus::Draft {
                plan.issues.push("select at least one change".into())
            }
            if plan.issues.is_empty() {
                let valid = if plan.status == PlanStatus::Applied {
                    state.preview_undo(head, record)
                } else {
                    let req = Request {
                        request_id: plan.id,
                        base: head.clone(),
                        actions: actions.clone(),
                    };
                    state.plan(&req, &BTreeMap::new(), None, 0).map(|_| ())
                };
                if let Err(e) = valid {
                    plan.issues.push(e.to_string())
                }
            }
            if plan.issues.is_empty()
                && actions.iter().any(|a| {
                    matches!(
                        a,
                        Action::Schedule { block: Some(_), .. } | Action::Segments { .. }
                    )
                })
            {
                let calendar = calendar.catch_up(state, head)?;
                (plan.conflicts, overlaps) = conflicts(
                    state,
                    calendar,
                    &actions,
                    zone,
                    record.scope,
                    strict,
                    &segments::targets(&plan, zone)?,
                );
            }
        }
        if plan.status == PlanStatus::Draft
            && let Some(basis) = &plan.basis
            && state.note_basis(record.scope).as_ref() != Some(basis)
        {
            plan.issues
                .push("范围资料已变化，请重新阅读并起草计划。".into());
        }
        let payload = serde_json::to_vec(&(
            head.root,
            head.epoch,
            record.seq,
            record.scope,
            &record.timezone,
            &plan,
            inputs,
            edges,
            overlaps,
        ))?;
        plan.proof = hex::encode(Sha256::digest(payload));
        Ok(Preview {
            plan,
            actions,
            inverse,
        })
    }
}

// Evaluate overlaps in the selected final calendar. A slot being vacated
// elsewhere in this decision must not cause a false conflict.
fn conflicts(
    state: &State,
    calendar: &Calendar,
    actions: &[Action],
    zone: Tz,
    scope: Id,
    strict: bool,
    targets: &[segments::Target],
) -> (Vec<String>, Vec<(Id, TimeBlock)>) {
    let moves: BTreeMap<_, _> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Schedule { id, block } => {
                let extra = state
                    .item(*id)
                    .into_iter()
                    .flat_map(|w| w.extra_blocks.iter().copied());
                Some((*id, block.iter().copied().chain(extra).collect::<Vec<_>>()))
            }
            Action::Segments { id, blocks } => Some((*id, blocks.clone())),
            _ => None,
        })
        .collect();
    // The proof binds every occupied peer interval, even past the notice cap.
    // Each peer slot needs only one entry: all the proposed times are already
    // bound by the plan. Keep a separate, bounded set of pairs for display.
    const NOTICE_LIMIT: usize = 64;
    let mut notices = BTreeSet::new();
    let mut bound = BTreeSet::new();
    let mut result = Vec::new();
    let mut overlaps = Vec::new();
    for (&id, b) in moves
        .iter()
        .flat_map(|(id, slots)| slots.iter().map(move |b| (id, b)))
    {
        let Some(number) = segments::changed_target(targets, state, id, *b) else {
            continue;
        };
        // Calendar buckets may return the same work for several UTC dates.
        let mut visited = BTreeSet::new();
        for other in calendar
            .overlaps(b.start, b.end)
            .chain(moves.keys().copied())
        {
            if other == id || !visited.insert(other) {
                continue;
            }
            let Some(w) = state.item(other) else { continue };
            let hidden = strict && !state.visible(Some(scope), other, true);
            let mut visit = |slot: TimeBlock| {
                if slot.start >= b.end || slot.end <= b.start {
                    return;
                }
                if bound.insert((other, slot.start, slot.end)) {
                    overlaps.push((other, slot));
                }
                if notices.len() > NOTICE_LIMIT {
                    return;
                }
                // Hidden contacts stay one opaque notice per peer for each
                // reviewed interval. Their individual times remain bound.
                let peer_start = if hidden { b.start } else { slot.start };
                let key = if id < other {
                    (id, b.start, other, peer_start)
                } else {
                    (other, peer_start, id, b.start)
                };
                if !notices.insert(key) {
                    return;
                }
                if notices.len() > NOTICE_LIMIT {
                    result.truncate(NOTICE_LIMIT - 1);
                    result.push("还有同时段工作，已省略其余提示。可并行安排。".into());
                    return;
                }
                let prefix = number.map_or_else(|| id.to_string(), |n| format!("{id} · 第 {n} 行"));
                if hidden {
                    result.push(format!("{prefix} · 其他范围已占用"));
                } else {
                    let label = if state.includes(Some(scope), other) {
                        format!("{} ({other})", w.title)
                    } else {
                        "其他范围已占用".to_owned()
                    };
                    result.push(format!("{prefix} · {label} {}", interval(Some(slot), zone)));
                }
            };
            match moves.get(&other) {
                Some(blocks) => blocks.iter().copied().for_each(&mut visit),
                None => w.blocks().for_each(visit),
            }
        }
    }
    (result, overlaps)
}
