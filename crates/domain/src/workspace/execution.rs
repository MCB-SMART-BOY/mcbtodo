//! An assignment records responsibility, never a grant. Member IDs are
//! checked against current home-scope access before new decisions. Immutable
//! history can still be read after the grant has gone away.
use super::*;
use access::Right;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Performer {
    Me,
    /// A workspace user ID. Display names are never used for identity.
    Member(Id),
    Person(String),
    Agent(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub executor: Option<Performer>,
    pub reviewer: Option<Performer>,
    #[serde(default)]
    pub observers: Vec<Performer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    PendingReview,
    Failed,
    Approved,
    Returned,
    Stopped,
}

/// Timed foreground questions record receipt independently of a human's
/// decision to share a result. Older runs have no delivery marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentDelivery {
    ReceiptOnly,
    Shared,
}

const PRIVATE_RECEIPT: &str = "已收到 Agent 返回。只记录收件，尚未共享成果。请向发起人核对。";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub id: Id,
    pub executor: Performer,
    pub planned: Option<TimeBlock>,
    pub assignment: Assignment,
    pub assigned_by: Id,
    pub started: DateTime<Utc>,
    pub started_by: Id,
    pub ended: Option<DateTime<Utc>>,
    pub ended_by: Option<Id>,
    pub status: RunStatus,
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_delivery: Option<AgentDelivery>,
    pub feedback: String,
    pub reviewed_by: Option<Id>,
    pub reviewed_with: Option<Assignment>,
    pub review_assigned_by: Option<Id>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    pub assignment: Assignment,
    pub assigned_by: Option<Id>,
    pub runs: Vec<Run>,
}

impl Execution {
    pub fn is_empty(&self) -> bool {
        self.assigned_by.is_none()
            && self.runs.is_empty()
            && self.assignment == Assignment::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum RunUpdate {
    Start {
        item: Id,
        run: Id,
        executor: Performer,
        at: DateTime<Utc>,
    },
    Finish {
        item: Id,
        run: Id,
        at: DateTime<Utc>,
        success: bool,
        result: String,
    },
    /// Stop the timer without publishing a private reply.
    Receive {
        item: Id,
        run: Id,
        at: DateTime<Utc>,
    },
    /// Publish one checked result before review, preserving the end time.
    Deliver { item: Id, run: Id, result: String },
    Stop {
        item: Id,
        run: Id,
        at: DateTime<Utc>,
        reason: String,
    },
    Review {
        item: Id,
        run: Id,
        approve: bool,
        feedback: String,
    },
}

impl RunUpdate {
    pub fn item(&self) -> Id {
        match self {
            Self::Start { item, .. }
            | Self::Finish { item, .. }
            | Self::Receive { item, .. }
            | Self::Deliver { item, .. }
            | Self::Stop { item, .. }
            | Self::Review { item, .. } => *item,
        }
    }
}

impl Performer {
    /// Free-form people and agents are labels. A name match is not a login.
    fn account(&self, assigned_by: Id) -> Option<Id> {
        match self {
            Self::Member(id) => Some(*id),
            Self::Me => Some(assigned_by),
            Self::Agent(_) | Self::Person(_) => None,
        }
    }

    fn recorder(role: Option<&Self>, assigned_by: Id) -> Id {
        role.and_then(|p| p.account(assigned_by))
            .unwrap_or(assigned_by)
    }
}

impl State {
    /// Check final after-images of new edits only. Historical records must
    /// remain readable, including an unfinished item filed back out of inbox.
    pub(super) fn check_execution_locations(&self, changes: &[Change]) -> Valid<()> {
        for change in changes {
            let Change::Item(next) = change else { continue };
            let execution = &next.execution;
            let Some(run) = execution.runs.last().filter(|run| run.pending()) else {
                continue;
            };
            let old = self
                .item(next.id)
                .ok_or(Invalid::Rule("unknown work item"))?;
            check(
                old.inbox || !next.inbox,
                "finish execution and review before returning work to the inbox",
            )?;
            if old.home != next.home {
                // Background workers are bound to the exact scope of launch.
                check(
                    run.status != RunStatus::Running,
                    "finish or stop the active run before moving work to another scope",
                )?;
                let issuer = execution
                    .assigned_by
                    .ok_or(Invalid::Rule("missing assigning user"))?;
                let reviewer = Performer::recorder(execution.assignment.reviewer.as_ref(), issuer);
                check(
                    self.allowed(reviewer, next.home, Right::Write),
                    "finish review or assign a reviewer with write access to the destination",
                )?;
            }
        }
        Ok(())
    }

    /// Check the authenticated user, not a subject supplied in the request.
    /// The enclosing service separately checks session and selected scope.
    pub fn may_record_execution(&self, user: Id, management: bool, action: &Action) -> bool {
        let item = match action {
            Action::Assign { id, .. } => *id,
            Action::Run { update } => update.item(),
            _ => return false,
        };
        let Some(work) = self.item(item) else {
            return false;
        };
        let allowed = |id, right| self.allowed(id, work.home, right);
        let owner = management && self.is_manager(user);
        if !owner
            && !self
                .available_grants(user, work.home)
                .any(|g| g.rights.contains(&Right::Write))
        {
            return false;
        }
        let execution = &work.execution;
        match action {
            Action::Assign { assignment, .. } => {
                // Do not allow another writer to replace a pending reviewer
                // with themselves. A local owner can recover orphaned roles.
                (owner || execution.assigned_by.is_none_or(|id| id == user))
                    && assignment
                        .executor
                        .iter()
                        .chain(&assignment.reviewer)
                        .filter_map(|role| role.account(user))
                        .all(|id| allowed(id, Right::Write))
                    && assignment
                        .observers
                        .iter()
                        .filter_map(|role| role.account(user))
                        .all(|id| allowed(id, Right::Read))
            }
            Action::Run { update } => {
                let Some(issuer) = execution.assigned_by else {
                    return false;
                };
                let responsible = |role| Performer::recorder(role, issuer) == user;
                match update {
                    RunUpdate::Start { .. } => responsible(execution.assignment.executor.as_ref()),
                    RunUpdate::Review { .. } => responsible(execution.assignment.reviewer.as_ref()),
                    RunUpdate::Receive { .. } | RunUpdate::Deliver { .. } => execution
                        .runs
                        .last()
                        .is_some_and(|run| run.started_by == user),
                    RunUpdate::Finish { .. } | RunUpdate::Stop { .. } => {
                        execution.runs.last().is_some_and(|run| {
                            run.started_by == user
                                || (owner
                                    && !matches!(update, RunUpdate::Finish { success: true, .. })
                                    && !allowed(run.started_by, Right::Write))
                        })
                    }
                }
            }
            _ => false,
        }
    }

    pub(super) fn plan_execution(
        &self,
        plan: &mut Plan,
        actions: &[Action],
        user: Id,
        management: bool,
        now: i64,
    ) -> Valid<()> {
        check(
            actions.len() <= 24,
            "at most 24 execution updates per batch",
        )?;
        let mut seen = BTreeSet::new();
        for action in actions {
            let id = match action {
                Action::Assign { id, .. } => *id,
                Action::Run { update } => update.item(),
                _ => return Err(Invalid::Rule("expected only execution updates")),
            };
            check(
                seen.insert(id),
                "only one execution update per work in a batch",
            )?;
            check(
                self.may_record_execution(user, management, action),
                "execution role or permission denied",
            )?;
            let old = self.item(id).ok_or(Invalid::Rule("unknown work item"))?;
            let mut work = old.clone();
            match action {
                Action::Assign { assignment, .. } => {
                    let last = work.execution.runs.last().map(|r| r.status);
                    check(
                        last != Some(RunStatus::Running),
                        "finish the active run before reassignment",
                    )?;
                    check(
                        work.executable() || last == Some(RunStatus::PendingReview),
                        "assign active work or a pending review only",
                    )?;
                    check(
                        !(assignment.observers.contains(&Performer::Me)
                            && assignment.observers.contains(&Performer::Member(user))),
                        "duplicate observer",
                    )?;
                    work.execution.assignment.clone_from(assignment);
                    work.execution.assigned_by = Some(user);
                }
                Action::Run { update } => {
                    if matches!(update, RunUpdate::Start { .. }) {
                        check(self.ready(id), "work is inactive, in the inbox or blocked")?;
                    }
                    // Bind the run to the actual interval containing its recorded
                    // start, including starts recorded later by another client.
                    let planned = match update {
                        RunUpdate::Start { at, .. } => work.planned_at(*at),
                        _ => None,
                    };
                    work.execution.update(update, user, planned, now)?;
                    // Derive the receipt from the accepted transition, never from
                    // the input label, a name, or a later snapshot of the item.
                    if actions.len() == 1 && !management {
                        plan.receipt.effect = work.execution.member_effect(id, user, update);
                    }
                }
                _ => unreachable!(),
            }
            work.validate()?;
            if work != *old {
                work.rev += 1;
                plan.changes.push(Change::Item(work));
            }
        }
        Ok(())
    }
}

impl Execution {
    fn member_effect(&self, item: Id, user: Id, update: &RunUpdate) -> Option<access::Effect> {
        use service::RunOperation;
        let operation = match update {
            RunUpdate::Start { .. } => RunOperation::Start,
            RunUpdate::Finish { .. } => RunOperation::Finish,
            RunUpdate::Stop { .. } => RunOperation::Stop,
            _ => return None,
        };
        let run = self.runs.last()?;
        (run.executor == Performer::Member(user) && run.started_by == user).then_some(
            access::Effect::Run {
                item,
                run: run.id,
                operation,
                status: run.status,
            },
        )
    }

    fn update(
        &mut self,
        update: &RunUpdate,
        user: Id,
        planned: Option<TimeBlock>,
        now: i64,
    ) -> Valid<()> {
        let assigned_by = self
            .assigned_by
            .ok_or(Invalid::Rule("assign an executor first"))?;
        match update {
            RunUpdate::Start {
                run, executor, at, ..
            } => {
                check(
                    self.assignment.executor.as_ref() == Some(executor),
                    "executor changed",
                )?;
                check(
                    at.timestamp_micros() <= now,
                    "actual start cannot be in the future",
                )?;
                check(
                    self.runs.last().is_none_or(|r| !r.pending()),
                    "already running or awaiting review",
                )?;
                self.runs.push(Run {
                    id: *run,
                    executor: executor.clone(),
                    planned,
                    assignment: self.assignment.clone(),
                    assigned_by,
                    started: *at,
                    started_by: user,
                    ended: None,
                    ended_by: None,
                    status: RunStatus::Running,
                    result: String::new(),
                    feedback: String::new(),
                    reviewed_by: None,
                    reviewed_with: None,
                    agent_delivery: None,
                    review_assigned_by: None,
                });
            }
            RunUpdate::Finish { run, at, .. }
            | RunUpdate::Receive { run, at, .. }
            | RunUpdate::Stop { run, at, .. } => {
                let active = self
                    .runs
                    .last_mut()
                    .filter(|r| r.id == *run && r.status == RunStatus::Running)
                    .ok_or(Invalid::Rule("expected the current running record"))?;
                check(
                    at.timestamp_micros() <= now,
                    "actual end cannot be in the future",
                )?;
                let (status, result) = match update {
                    RunUpdate::Receive { .. } => {
                        check(
                            active.started_by == user
                                && matches!(active.executor, Performer::Agent(_)),
                            "expected the starter of an agent run",
                        )?;
                        active.agent_delivery = Some(AgentDelivery::ReceiptOnly);
                        (RunStatus::PendingReview, PRIVATE_RECEIPT)
                    }
                    RunUpdate::Stop { reason, .. } => (RunStatus::Stopped, reason.as_str()),
                    RunUpdate::Finish {
                        result, success, ..
                    } => (
                        if *success {
                            RunStatus::PendingReview
                        } else {
                            RunStatus::Failed
                        },
                        result.as_str(),
                    ),
                    _ => unreachable!(),
                };
                active.status = status;
                active.result = result.to_owned();
                active.ended = Some(*at);
                active.ended_by = Some(user);
            }
            RunUpdate::Deliver { run, result, .. } => {
                let active = self
                    .runs
                    .last_mut()
                    .filter(|r| r.id == *run && r.can_deliver(user))
                    .ok_or(Invalid::Rule(
                        "expected an unreviewed agent receipt from this starter",
                    ))?;
                check(
                    result.trim() != PRIVATE_RECEIPT,
                    "expected a checked result",
                )?;
                active.result.clone_from(result);
                active.agent_delivery = Some(AgentDelivery::Shared);
            }
            RunUpdate::Review {
                run,
                approve,
                feedback,
                ..
            } => {
                let active = self
                    .runs
                    .last_mut()
                    .filter(|r| r.id == *run && r.status == RunStatus::PendingReview)
                    .ok_or(Invalid::Rule("expected a pending result"))?;
                active.status = if *approve {
                    RunStatus::Approved
                } else {
                    RunStatus::Returned
                };
                active.feedback.clone_from(feedback);
                active.reviewed_by = Some(user);
                active.reviewed_with = Some(self.assignment.clone());
                active.review_assigned_by = Some(assigned_by);
            }
        }
        Ok(())
    }
}

impl Assignment {
    fn check_accounts(&self, users: &BTreeMap<Id, User>) -> Valid<()> {
        for role in self
            .executor
            .iter()
            .chain(&self.reviewer)
            .chain(&self.observers)
        {
            if let Performer::Member(id) = role {
                check(users.contains_key(id), "unknown assignment member")?;
            }
        }
        Ok(())
    }

    fn validate(&self) -> Valid<()> {
        check(self.observers.len() <= 16, "at most 16 observers")?;
        for (i, role) in self.observers.iter().enumerate() {
            check(!self.observers[..i].contains(role), "duplicate observer")?;
        }
        for role in self
            .executor
            .iter()
            .chain(&self.reviewer)
            .chain(&self.observers)
        {
            if let Performer::Person(name) | Performer::Agent(name) = role {
                check(
                    !name.is_empty()
                        && name == name.trim()
                        && name.len() <= 256
                        && !name.chars().any(char::is_control),
                    "expected a nonempty performer label up to 256 bytes",
                )?;
            }
        }
        Ok(())
    }
}

impl Run {
    /// Also requires current write access and this run still being the last one.
    pub fn can_deliver(&self, user: Id) -> bool {
        self.agent_delivery == Some(AgentDelivery::ReceiptOnly)
            && self.status == RunStatus::PendingReview
            && self.started_by == user
            && self.ended_by == Some(user)
            && matches!(self.executor, Performer::Agent(_))
    }

    fn pending(&self) -> bool {
        matches!(self.status, RunStatus::Running | RunStatus::PendingReview)
    }

    fn validate(&self) -> Valid<()> {
        self.assignment.validate()?;
        check(
            self.assignment.executor.as_ref() == Some(&self.executor)
                && self
                    .executor
                    .account(self.assigned_by)
                    .is_none_or(|id| id == self.started_by),
            "execution does not match its assignment",
        )?;
        if let Some(block) = self.planned {
            block.validate()?;
        }
        let actual = |at: DateTime<Utc>| {
            (1..=9999).contains(&at.year()) && at.timestamp_subsec_nanos() < 1_000_000_000
        };
        check(actual(self.started), "invalid actual start")?;
        if self.status == RunStatus::Running {
            check(
                self.ended.is_none() && self.ended_by.is_none() && self.result.is_empty(),
                "running work cannot have an outcome",
            )?;
        } else {
            check(
                self.ended
                    .is_some_and(|at| actual(at) && at >= self.started)
                    && self.ended_by.is_some(),
                "invalid actual end",
            )?;
            check(
                !self.result.trim().is_empty()
                    && self.result.len() <= 8192
                    && !self.result.contains('\0'),
                "expected a result up to 8192 bytes",
            )?;
        }
        if let Some(delivery) = self.agent_delivery {
            check(
                matches!(self.executor, Performer::Agent(_))
                    && self.started_by == self.assigned_by
                    && self.ended_by == Some(self.started_by)
                    && matches!(
                        self.status,
                        RunStatus::PendingReview | RunStatus::Approved | RunStatus::Returned
                    )
                    && ((delivery == AgentDelivery::ReceiptOnly)
                        == (self.result.trim() == PRIVATE_RECEIPT)),
                "invalid agent delivery",
            )?;
        }
        if matches!(self.status, RunStatus::Approved | RunStatus::Returned) {
            self.reviewed_with
                .as_ref()
                .ok_or(Invalid::Rule("missing review assignment"))?
                .validate()?;
            if let Some(Performer::Member(id)) = self
                .reviewed_with
                .as_ref()
                .and_then(|a| a.reviewer.as_ref())
            {
                check(
                    self.reviewed_by == Some(*id),
                    "review does not match its assigned member",
                )?;
            }
            check(
                self.reviewed_by.is_some() && self.review_assigned_by.is_some(),
                "missing review recorder",
            )?;
            check(
                (self.status == RunStatus::Approved || !self.feedback.trim().is_empty())
                    && self.feedback.len() <= 4096
                    && !self.feedback.contains('\0'),
                "expected feedback up to 4096 bytes, required for returns",
            )?;
        } else {
            check(
                self.reviewed_by.is_none()
                    && self.reviewed_with.is_none()
                    && self.review_assigned_by.is_none()
                    && self.feedback.is_empty(),
                "unexpected review",
            )?;
        }
        Ok(())
    }
}

impl Execution {
    pub(super) fn validate(&self) -> Valid<()> {
        if self.is_empty() {
            return Ok(());
        }
        check(self.assigned_by.is_some(), "missing assigning user")?;
        self.assignment.validate()?;
        let mut seen = BTreeSet::new();
        let mut previous = None;
        for (index, run) in self.runs.iter().enumerate() {
            check(
                !run.id.is_nil() && seen.insert(run.id),
                "duplicate or nil execution ID",
            )?;
            check(
                !run.pending() || index + 1 == self.runs.len(),
                "unfinished prior run",
            )?;
            check(
                previous.is_none_or(|end| end <= run.started),
                "another run on this work overlaps",
            )?;
            run.validate()?;
            previous = run.ended;
        }
        Ok(())
    }

    pub(super) fn check_accounts(&self, users: &BTreeMap<Id, User>) -> Valid<()> {
        self.assignment.check_accounts(users)?;
        for run in &self.runs {
            run.assignment.check_accounts(users)?;
            if let Some(review) = &run.reviewed_with {
                review.check_accounts(users)?;
            }
        }
        let actors = self
            .assigned_by
            .into_iter()
            .chain(self.runs.iter().flat_map(|r| {
                [
                    Some(r.assigned_by),
                    Some(r.started_by),
                    r.ended_by,
                    r.reviewed_by,
                    r.review_assigned_by,
                ]
                .into_iter()
                .flatten()
            }));
        for id in actors {
            check(users.contains_key(&id), "unknown user in execution history")?;
        }
        Ok(())
    }
}
