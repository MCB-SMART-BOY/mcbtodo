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
    workspace::{Action, Proposal, TimeBlock},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

struct Preview {
    plan: DayPlan,
    actions: Vec<Action>,
    inverse: Vec<Action>,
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
    pub(super) fn can_view_plan(&self, state: &State, p: &Proposal) -> bool {
        if !self.restricted() {
            return true;
        }
        let visible = |id| state.visible(Some(p.scope), id, true);
        p.plan.rows.iter().all(|r| {
            visible(r.id)
                && match &r.edit {
                    Edit::Dependency { prerequisite, .. } => {
                        prerequisite.parse().is_ok_and(visible)
                    }
                    _ => true,
                }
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
        Ok(all.into_iter().map(|p| p.plan.summary()).collect())
    }

    fn inspect(&mut self, scope: Id, id: Id) -> Result<(&Proposal, Preview)> {
        let state = self.workspace.current()?;
        let record = state
            .proposal(id)
            .filter(|p| p.scope == scope)
            .context("unknown plan in scope")?;
        ensure!(self.can_view_plan(state, record), "unknown plan in scope");
        for row in &record.plan.rows {
            if record.plan.status != PlanStatus::Draft && !row.selected {
                continue;
            }
            if !state.includes(Some(scope), row.id)
                || matches!(&row.edit, Edit::Dependency { prerequisite, .. }
                    if !state.includes(Some(scope), prerequisite.parse()?))
            {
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
        let decision = match request {
            PlanRequest::List => return Ok(PlanResponse::Plans(self.summaries(Some(scope))?)),
            PlanRequest::Workbench { .. } => bail!("use the workspace board"),
            PlanRequest::Show { id } => self.inspect(scope, id)?.1.plan,
            PlanRequest::Draft { source, edits } => {
                ensure!(
                    !source.trim().is_empty()
                        && source.len() <= 128
                        && !source.chars().any(char::is_control),
                    "invalid plan source"
                );
                self.draft(
                    scope,
                    zone,
                    Id::new_v4(),
                    source,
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
                ensure!(
                    record.plan.status == PlanStatus::Draft,
                    "only drafts can be revised"
                );
                ensure!(
                    record.timezone == zone.name(),
                    "revise this plan in {}",
                    record.timezone
                );
                ensure!(
                    preview.plan.proof == proof,
                    "stale plan proof. Review the new differences"
                );
                let source = record.plan.source.clone();
                self.draft(scope, zone, id, source, rows)?
            }
            PlanRequest::Apply { id, proof } => {
                self.decide(scope, id, proof, PlanStatus::Applied)?
            }
            PlanRequest::Undo { id, proof } => self.decide(scope, id, proof, PlanStatus::Undone)?,
        };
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
        choices: Vec<PlanChoice>,
    ) -> Result<DayPlan> {
        ensure!(
            (1..=MAX_PLAN_ROWS).contains(&choices.len()),
            "expected 1 to {MAX_PLAN_ROWS} edits"
        );
        ensure!(
            serde_json::to_vec(&choices)?.len() <= 65536,
            "plan exceeds 64 KiB"
        );
        let state = self.workspace.current()?;
        let head = self.workspace.head();
        let strict = self.restricted();
        let mut resolve = |s: &mut String| -> Result<Id> {
            let id =
                self.titles
                    .resolve(std::slice::from_ref(s), Some(scope), state, head, strict)?[0]
                    .id;
            *s = id.to_string();
            Ok(id)
        };
        let mut rows = Vec::with_capacity(choices.len());
        for PlanChoice { selected, mut edit } in choices {
            let (key, rev) = target(&mut edit)?;
            ensure!(
                rev.take().is_none_or(|v| v == head.digest),
                "stale expected_revision. Refresh workspace"
            );
            let id = resolve(key)?;
            if let Edit::Dependency { prerequisite, .. } = &mut edit {
                resolve(prerequisite)?;
            }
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
        ensure!(
            matches!(
                (record.plan.status, status),
                (PlanStatus::Draft, PlanStatus::Applied)
                    | (PlanStatus::Applied, PlanStatus::Undone)
            ),
            "plan already decided"
        );
        let Preview {
            mut plan,
            actions,
            inverse,
        } = preview;
        let mut record = record.clone();
        ensure!(
            plan.proof == proof,
            "stale plan proof. Review the new differences"
        );
        ensure!(
            plan.issues.is_empty(),
            "cannot decide plan: {}",
            plan.issues.join(", ")
        );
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
        let mut fields = BTreeSet::new();
        let mut overlaps = Vec::new();
        if plan.status == PlanStatus::Draft {
            for (i, row) in plan.rows.iter_mut().enumerate() {
                let id = row.id;
                let w = state.item(id).context("missing plan item")?;
                row.title.clone_from(&w.title);
                inputs.insert(id, w.rev);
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
                        let (original, to) = match &row.edit {
                            Edit::Schedule {
                                start,
                                end,
                                replace,
                                preview,
                                ..
                            } => {
                                ensure!(!preview, "plan rows cannot include a nested preview");
                                (
                                    *replace,
                                    Some(block(
                                        parse_block(start, end, zone)
                                            .map_err(anyhow::Error::msg)?,
                                    )),
                                )
                            }
                            Edit::Unschedule { remove, .. } => (Some(*remove), None),
                            _ => unreachable!(),
                        };
                        if original.map(block) != w.block {
                            issue("time block changed. Specify the original interval to move it")
                        }
                        row.before = interval(w.block, zone);
                        row.after = interval(to, zone);
                        (
                            "time",
                            None,
                            Action::Schedule { id, block: to },
                            Action::Schedule { id, block: w.block },
                        )
                    }
                    Edit::Dependency {
                        prerequisite, add, ..
                    } => {
                        let p = prerequisite.parse()?;
                        let prior = state.requirement(id, p);
                        edges.push((id, p, prior));
                        let other = state.item(p).context("missing prerequisite")?;
                        inputs.insert(p, other.rev);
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
        } else if plan.status == PlanStatus::Applied {
            actions.clone_from(&record.undo);
            for (&id, &rev) in &record.revisions {
                let current = state.item(id).context("missing work")?.rev;
                inputs.insert(id, current);
                if current != rev {
                    plan.issues.push(format!("{id} changed since approval"))
                }
            }
            for &(id, p, expected) in &record.edges {
                let actual = state.requirement(id, p);
                edges.push((id, p, actual));
                if expected != actual {
                    plan.issues
                        .push(format!("dependency of {id} changed since approval"))
                }
            }
        }
        if plan.status != PlanStatus::Undone {
            if actions.is_empty() {
                plan.issues.push("select at least one change".into())
            }
            if plan.issues.is_empty() {
                let req = Request {
                    request_id: plan.id,
                    base: head.clone(),
                    actions: actions.clone(),
                };
                if let Err(e) = state.plan(&req, &BTreeMap::new(), None, 0) {
                    plan.issues.push(e.to_string())
                }
            }
            if plan.issues.is_empty()
                && actions
                    .iter()
                    .any(|a| matches!(a, Action::Schedule { block: Some(_), .. }))
            {
                let calendar = calendar.catch_up(state, head)?;
                (plan.conflicts, overlaps) =
                    conflicts(state, calendar, &actions, zone, record.scope, strict);
                if plan.conflicts.len() > 64 {
                    plan.conflicts.truncate(64);
                    plan.issues
                        .push("more than 64 conflicts. Narrow the selection".into())
                }
            }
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
) -> (Vec<String>, Vec<(Id, TimeBlock)>) {
    let moves: BTreeMap<_, _> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Schedule { id, block } => Some((*id, *block)),
            _ => None,
        })
        .collect();
    let mut pairs = BTreeSet::new();
    let mut result = Vec::new();
    let mut overlaps = Vec::new();
    for (&id, &b) in &moves {
        let Some(b) = b else { continue };
        for other in calendar
            .overlaps(b.start, b.end)
            .chain(moves.keys().copied())
        {
            if other == id {
                continue;
            }
            let Some(w) = state.item(other) else { continue };
            if let Some(slot) = moves.get(&other).copied().unwrap_or(w.block)
                && slot.start < b.end
                && slot.end > b.start
                && pairs.insert((id.min(other), id.max(other)))
            {
                overlaps.push((other, slot));
                if strict && !state.visible(Some(scope), other, true) {
                    result.push(format!("{id} · 其他范围已占用"));
                } else {
                    let label = if state.includes(Some(scope), other) {
                        format!("{} ({other})", w.title)
                    } else {
                        "其他范围已占用".to_owned()
                    };
                    result.push(format!("{id} · {label} {}", interval(Some(slot), zone)));
                }
                if result.len() > 64 {
                    return (result, overlaps);
                }
            }
        }
    }
    (result, overlaps)
}
