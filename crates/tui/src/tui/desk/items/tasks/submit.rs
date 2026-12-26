//! Only this module crosses the SDK boundary. No retry of a start or of a
//! submission with a missing receipt, including after a worker interruption.
use super::*;
use mcbtodo_client::ClientError;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
mod timed;
#[cfg(all(test, target_os = "linux"))]
pub(super) use timed::exercise_conflict;

pub(super) enum Operation {
    #[cfg(target_os = "linux")]
    Load,
    Locate(Id, Id, Id),
    Members,
    Directory(Id),
    CheckStarter(Id, Id),
    Assign(Id, Assignment),
    Update(RunUpdate),
    TimedPreview(Id),
    Foreground(Id, Id, String, Vec<VaultSkill>),
    Local(Vec<Id>),
    #[cfg(target_os = "linux")]
    Preview(Vec<Id>),
    #[cfg(target_os = "linux")]
    Start(Vec<BackgroundJob>),
    #[cfg(target_os = "linux")]
    Device(Id, Id),
    #[cfg(target_os = "linux")]
    Resolve(Id, Id, BackgroundState),
}
pub(super) enum Reply {
    #[cfg(target_os = "linux")]
    Rows(Vec<Row>, queue::Devices),
    Form(Edit),
    Jump(Id, Id),
    Members(HashMap<Id, String>),
    Saved(&'static str),
}

// Job snapshots carry private instruction text and must never appear in Debug.
// Dispatch is by a unique ticket, not by a serialized or printable job.
pub(in crate::tui::desk) struct Request {
    ticket: Id,
    pub(super) seen: Seen,
    recipient: Option<Recipient>,
    pub(super) op: Operation,
    pub(super) reply: Option<Reply>,
}
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Execution").field(&self.ticket).finish()
    }
}
impl PartialEq for Request {
    fn eq(&self, other: &Self) -> bool {
        self.ticket == other.ticket
    }
}
impl Eq for Request {}

impl Request {
    pub(super) fn send(desk: &Desk, op: Operation) -> Action {
        Action::Send(Submission::Tasks(Box::new(Self {
            ticket: Id::new_v4(),
            seen: Seen::at(desk),
            recipient: matches!(op, Operation::Foreground(..)).then(|| Recipient::of(desk)),
            op,
            reply: None,
        })))
    }
    pub(in crate::tui::desk) fn foreground(&self) -> bool {
        matches!(self.op, Operation::Foreground(..))
    }
    pub(in crate::tui::desk) fn changes_scope(&self) -> bool {
        matches!(self.op, Operation::Locate(home, ..) if home != self.seen.scope)
    }
    #[cfg(test)]
    pub(in crate::tui::desk) fn run(&mut self, desk: &mut Desk) -> Result<()> {
        self.run_cancellable(desk, &AtomicBool::new(false))
    }
    pub(in crate::tui::desk) fn run_cancellable(
        &mut self,
        desk: &mut Desk,
        stop: &AtomicBool,
    ) -> Result<()> {
        ensure!(
            !self.foreground() || !stop.load(Ordering::Acquire),
            "已取消，未开始计时或发送"
        );
        ensure!(
            self.recipient
                .as_ref()
                .is_none_or(|r| *r == Recipient::of(desk)),
            "接收方已变化，请重新核对"
        );
        ensure!(
            self.seen == Seen::at(desk),
            "工作区或账号已变化，请重新核对"
        );
        use Operation::*;
        self.reply = Some(match &self.op {
            Members => Reply::Members(
                desk.scope_members()?
                    .into_iter()
                    .map(|m| (m.id, m.name))
                    .collect(),
            ),
            #[cfg(target_os = "linux")]
            Load => {
                let rows = desk.background_rows()?;
                let devices = queue::devices(desk, &rows);
                Reply::Rows(rows, devices)
            }
            Locate(home, item, run) => {
                ensure!(
                    *home == desk.scope || (desk.is_owner() && desk.session_id().is_none()),
                    "请核对当前范围"
                );
                if *home != desk.scope {
                    desk.enter_scope(*home)?;
                } else {
                    desk.refresh()?;
                }
                ensure!(
                    work(desk, *item)?
                        .item
                        .execution
                        .runs
                        .iter()
                        .any(|r| r.id == *run),
                    "记录已变化"
                );
                Reply::Jump(*item, *run)
            }
            op => {
                ensure!(
                    desk.can_write_work() && desk.write_status() == WriteStatus::Ready,
                    "请核对写入权限和上次回执"
                );
                match op {
                    Directory(item) => {
                        let row = work(desk, *item)?;
                        let mut members = desk.scope_members()?;
                        members.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
                        let programs = desk
                            .agent_programs()?
                            .into_iter()
                            .filter(|p| p.protocol != "tui")
                            .map(|p| p.name)
                            .collect();
                        Reply::Form(Edit::Roles(Box::new(roles::Roles::new(
                            desk, row, members, programs,
                        ))))
                    }
                    Assign(id, roles) => {
                        work(desk, *id)?;
                        desk.assign_work(*id, roles.clone())?;
                        Reply::Saved("已保存分工，未变更权限")
                    }
                    CheckStarter(id, run) => {
                        let current = running(desk, *id, *run)?;
                        ensure!(current.started_by != desk.user_id(), "启动账号已变化");
                        owner_may_end(desk, current)?;
                        Reply::Form(Edit::Record(*id, Decision::Failure))
                    }
                    Update(update) => {
                        let row = work(desk, update.item())?;
                        if let RunUpdate::Deliver { run, .. } = update {
                            ensure!(
                                row.item.execution.runs.last().is_some_and(
                                    |last| last.id == *run && last.can_deliver(desk.user_id())
                                ),
                                "收件状态已变化，请重新核对"
                            );
                        }
                        if let RunUpdate::Stop { item, run, .. }
                        | RunUpdate::Finish { item, run, .. } = update
                        {
                            let current = running(desk, *item, *run)?;
                            if matches!(update, RunUpdate::Finish { success: true, .. }) {
                                ensure!(
                                    current.started_by == desk.user_id()
                                        && !matches!(current.executor, Performer::Agent(_)),
                                    "仅启动账号可为人工执行登记成功"
                                );
                            }
                            if current.started_by != desk.user_id() {
                                owner_may_end(desk, current)?;
                            } else {
                                #[cfg(target_os = "linux")]
                                if matches!(current.executor, Performer::Agent(_))
                                    && !builtin(&current.executor)
                                {
                                    ensure!(
                                        desk.background_state(*item, *run)?.is_none(),
                                        "本机有后台记录，请先核对进程"
                                    );
                                }
                            }
                        }
                        ensure!(row.item.home == desk.scope, "工作归属已改变");
                        desk.update_runs(vec![update.clone()])?;
                        Reply::Saved("已登记执行记录，工作完成状态不变")
                    }
                    Local(ids) => {
                        ensure!(check_jobs(desk, ids)?, "请先核对本地分析");
                        local(desk, ids)?;
                        Reply::Saved("本地分析已结束，按 T 核对每项结果")
                    }
                    TimedPreview(id) => {
                        ensure!(!check_jobs(desk, &[*id])?, "请先选择会话程序");
                        let skills = desk.vault_skills().unwrap_or_default();
                        Reply::Form(Edit::Launch(form::Launch::timed(
                            *id,
                            desk.conversation_id(),
                            skills,
                        )))
                    }
                    Foreground(id, chat, text, skills) => {
                        ensure!(desk.conversation_id() == *chat, "会话已变化，请重新核对");
                        foreground(desk, *id, text, skills, stop, &mut self.reply)?;
                        Reply::Saved("已收到回复，按 c 查看会话。共享执行记录仅登记收件")
                    }
                    #[cfg(target_os = "linux")]
                    Preview(ids) => {
                        ensure!(!check_jobs(desk, ids)?, "本地任务无需派发");
                        let jobs = ids
                            .iter()
                            .map(|&id| desk.prepare_background(id))
                            .collect::<Result<Vec<_>>>()?;
                        // Unavailable local skills do not disable unassisted jobs.
                        let skills = desk.vault_skills().unwrap_or_default();
                        Reply::Form(Edit::Launch(form::Launch::new(jobs, skills)))
                    }
                    #[cfg(target_os = "linux")]
                    Start(jobs) => {
                        ensure!(
                            jobs.iter().all(|job| job.matches_preview(desk)),
                            "所选工作已变化，请重新核对"
                        );
                        desk.start_background(jobs)?;
                        Reply::Saved("已启动后台任务，按 T 查看执行")
                    }
                    #[cfg(target_os = "linux")]
                    Device(id, run) => {
                        let choice = match desk.background_state(*id, *run)? {
                            None => Decision::Failure,
                            Some(BackgroundState::Stopping | BackgroundState::Finishing) => {
                                bail!("后台正在停止或收尾，请等待记录更新")
                            }
                            Some(state) => Decision::Device(state),
                        };
                        Reply::Form(Edit::Record(*id, choice))
                    }
                    #[cfg(target_os = "linux")]
                    Resolve(id, run, state) => {
                        desk.refresh()?;
                        ensure!(
                            self.seen == Seen::at(desk)
                                && desk.can_write_work()
                                && desk.write_status() == WriteStatus::Ready
                                && desk.background_state(*id, *run)? == Some(*state),
                            "执行或设备状态已变化，请重读"
                        );
                        if *state == BackgroundState::Running {
                            desk.stop_background(*id, *run)?;
                            Reply::Saved("已请求停止，请核对最终状态")
                        } else {
                            desk.recover_background(*id, *run, *state)?;
                            Reply::Saved("已补记本机结果，未重新发送")
                        }
                    }
                    Locate(..) | Members => unreachable!(),
                    #[cfg(target_os = "linux")]
                    Load => unreachable!(),
                }
            }
        });
        Ok(())
    }
}

fn running(desk: &Desk, item: Id, run: Id) -> Result<&Run> {
    work(desk, item)?
        .item
        .execution
        .runs
        .last()
        .filter(|r| r.status == RunStatus::Running && r.id == run)
        .context("当前执行已变化，请重新核实")
}

fn owner_may_end(desk: &Desk, run: &Run) -> Result<()> {
    ensure!(
        desk.is_owner()
            && !desk
                .scope_members()?
                .iter()
                .any(|m| m.id == run.started_by && m.can_execute),
        "请由启动账号登记本次执行"
    );
    Ok(())
}

pub(super) fn work(desk: &Desk, id: Id) -> Result<&Row> {
    desk.view
        .rows
        .iter()
        .find(|r| r.item.id == id && r.item.home == desk.scope && !r.item.inbox)
        .context("找不到工作，请先进入归属范围")
}

pub(super) fn check_jobs(desk: &Desk, ids: &[Id]) -> Result<bool> {
    let mut seen = HashSet::new();
    let mut local = None;
    for &id in ids {
        let row = work(desk, id)?;
        let e = &row.item.execution;
        let actor = e.assignment.executor.as_ref().context("按 A 指派 Agent")?;
        ensure!(
            seen.insert(id)
                && row.ready
                && e.assigned_by == Some(desk.user_id())
                && matches!(actor,Performer::Agent(name) if name!="local")
                && e.runs.last().is_none_or(|r| !matches!(
                    r.status,
                    RunStatus::Running | RunStatus::PendingReview
                )),
            "请由指派人选择已就绪且没有执行中或待复核记录的 Agent 工作"
        );
        ensure!(
            local.get_or_insert(builtin(actor)) == &builtin(actor),
            "请分开运行本地分析与外部 Agent"
        );
    }
    let local = local.context("请先选择工作")?;
    ensure!(
        ids.len() <= if local { 24 } else { 8 },
        "一次最多启动 8 个后台任务或 24 项本地分析"
    );
    Ok(local)
}

fn begin(desk: &mut Desk, ids: &[Id]) -> Result<Vec<(Id, Id, Performer)>> {
    let mut jobs = vec![];
    let mut updates = vec![];
    for &item in ids {
        let executor = work(desk, item)?
            .item
            .execution
            .assignment
            .executor
            .clone()
            .context("缺少执行者")?;
        let run = Id::new_v4();
        updates.push(RunUpdate::Start {
            item,
            run,
            at: Utc::now(),
            executor: executor.clone(),
        });
        jobs.push((item, run, executor));
    }
    desk.update_runs(updates)?;
    ensure!(
        desk.write_status() == WriteStatus::Ready
            && jobs
                .iter()
                .all(|(id, run, actor)| work(desk, *id).is_ok_and(|r| r
                    .item
                    .execution
                    .runs
                    .last()
                    .is_some_and(|v| v.id == *run
                        && v.started_by == desk.user_id()
                        && v.executor == *actor
                        && v.status == RunStatus::Running))),
        "尚未确认开始记录，未运行。请先核对回执"
    );
    Ok(jobs)
}

fn finish_updates(desk: &mut Desk, updates: Vec<RunUpdate>) -> Result<()> {
    ensure!(
        desk.write_status() == WriteStatus::Ready,
        "请先核对写入回执与执行中的工作"
    );
    let before = Seen::at(desk);
    let result = desk.update_runs(updates.clone());
    // A confirmed conflict rejected the finish. Preserve the timestamps and
    // recheck every run before retrying once. Never retry an uncertain write,
    // the start, a local computation or a model call.
    if !matches!(
        result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<ClientError>()),
        Some(ClientError::Conflict)
    ) || desk.write_status() != WriteStatus::Ready
    {
        return result;
    }
    desk.refresh().context("执行结束冲突，请刷新后核对")?;
    ensure!(
        before.user == desk.user_id()
            && before.session == desk.session_id()
            && before.scope == desk.scope
            && before.cursor.root == desk.view.cursor.root
            && before.cursor.epoch == desk.view.cursor.epoch
            && desk.can_write_work()
            && desk.write_status() == WriteStatus::Ready
            && updates.iter().all(|update| {
                let (RunUpdate::Finish { item, run, .. } | RunUpdate::Receive { item, run, .. }) =
                    update
                else {
                    return false;
                };
                running(desk, *item, *run).is_ok_and(|r| r.started_by == before.user)
            }),
        "其他窗口更改了本次执行，请核对共享记录"
    );
    desk.update_runs(updates)
}

fn foreground(
    desk: &mut Desk,
    id: Id,
    text: &str,
    skills: &[VaultSkill],
    stop: &AtomicBool,
    receipt: &mut Option<Reply>,
) -> Result<()> {
    let before = work(desk, id)?.clone();
    let user = desk.user_id();
    let chat = desk.conversation_id();
    let recipient = Recipient::of(desk);
    let zone = desk.zone;
    let seen = Seen::at(desk);
    let agent = desk.agent_name().to_owned();
    ensure!(
        desk.focus == Some(id)
            && !check_jobs(desk, &[id])?
            && before.item.execution.assignment.executor == Some(Performer::Agent(agent.clone())),
        "请核对所选工作和当前会话 Agent"
    );
    ensure!(
        !desk.refresh_agent_access() && desk.agent_access().blocked(true).is_none(),
        "请核对 Agent 附件权限"
    );
    desk.validate_active_service()?;
    // Reject a changed attachment before creating a shared start. The SDK
    // verifies it again as it prepares the actual one-turn request.
    if !skills.is_empty() {
        let current = desk.vault_skills()?;
        ensure!(
            skills.iter().all(|skill| current.contains(skill)),
            "技能或权限已变化，请重新核对"
        );
    }
    ensure!(!stop.load(Ordering::Acquire), "已取消，未开始计时或发送");
    let run = begin(desk, &[id]).with_context(|| {
        if desk.write_needs_refresh() {
            "共享开始已保存，未发送问题。请刷新后核对执行"
        } else {
            "共享开始未确认，未发送问题。请先核对工作和回执"
        }
    })?[0]
        .1;
    let mut now = work(desk, id)?.clone();
    let started = now.item.execution.runs.pop().context("缺少开始记录")?;
    ensure!(
        started.id == run
            && started.assigned_by == user
            && started.assignment == before.item.execution.assignment
            && started.planned == before.item.planned_at(started.started)
            && before.item.rev.checked_add(1) == Some(now.item.rev),
        "工作已变化，未发送。请核对开始记录"
    );
    now.item.rev = before.item.rev;
    ensure!(
        now == before
            && desk.scope == seen.scope
            && desk.user_id() == user
            && desk.session_id() == seen.session
            && desk.view.cursor.root == seen.cursor.root
            && desk.view.cursor.epoch == seen.cursor.epoch
            && seen.cursor.seq.checked_add(1) == Some(desk.view.cursor.seq)
            && desk.view.date == seen.date
            && desk.zone == zone
            && Recipient::of(desk) == recipient
            && desk.can_write_work()
            && desk.write_status() == WriteStatus::Ready
            && desk.conversation_id() == chat
            && desk.agent_name() == agent
            && desk.focus == Some(id)
            && !desk.refresh_agent_access()
            && desk.agent_access().blocked(true).is_none(),
        "工作或会话已变化，未发送。请核对开始记录"
    );
    desk.validate_active_service()?;
    timed::dispatch(
        desk,
        stop,
        receipt,
        |desk| desk.ask_with_skills(text, true, skills),
        |desk| timed::finish(desk, id, run),
    )
}

fn local(desk: &mut Desk, ids: &[Id]) -> Result<()> {
    let jobs = begin(desk, ids)?;
    // The start receipt has been checked for the entire batch. Share a
    // read-only projection, never the session or its write queue.
    let rows = &desk.view.rows;
    let updates = std::thread::scope(|scope| {
        let mut workers = Vec::with_capacity(jobs.len());
        for (item, run, actor) in jobs {
            let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
                let row = rows
                    .iter()
                    .find(|r| r.item.id == item)
                    .context("工作已移出")?;
                analysis(rows, row, &actor).map(|text| (Utc::now(), text))
            });
            workers.push((item, run, worker));
        }
        workers
            .into_iter()
            .map(|(item, run, worker)| {
                let result = worker
                    .context("启动分析失败")
                    .and_then(|h| h.join().map_err(|_| anyhow::anyhow!("分析中断"))?);
                let success = result.is_ok();
                let (at, result) = result.unwrap_or_else(|e| (Utc::now(), e.to_string()));
                RunUpdate::Finish {
                    item,
                    run,
                    at,
                    success,
                    result,
                }
            })
            .collect()
    });
    finish_updates(desk, updates).context("分析已结束，请核对写入回执")
}

// Only publish aggregate counts for visible peers with the same owner.
fn analysis(rows: &[Row], row: &Row, actor: &Performer) -> Result<String> {
    let peers = rows
        .iter()
        .filter(|r| r.item.home == row.item.home && !r.item.inbox);
    if matches!(actor,Performer::Agent(name) if name==SCHEDULE) {
        let mut edge = row
            .item
            .blocks()
            .map(|b| b.start)
            .min()
            .context("尚未安排时间，请先排期")?;
        let duration: chrono::Duration = row.item.blocks().map(|b| b.end - b.start).sum();
        let mut windows = Vec::new();
        let mut concurrent = 0;
        for peer in peers.filter(|r| r.item.id != row.item.id && r.item.status.is_active()) {
            let before = windows.len();
            for b in peer.item.blocks() {
                for own in row.item.blocks() {
                    let start = own.start.max(b.start);
                    let end = own.end.min(b.end);
                    if start < end {
                        windows.push((start, end));
                    }
                }
            }
            if windows.len() > before {
                concurrent += 1;
            }
        }
        windows.sort_unstable();
        let mut overlap = chrono::Duration::zero();
        for &(a, b) in &windows {
            if b > edge {
                overlap += b - a.max(edge);
                edge = b;
            }
        }
        return Ok(format!(
            "排期 {} 分钟，同归属未完成工作中 {} 项与之并行，共重叠 {} 分钟。原排期保持不变。",
            duration.num_minutes(),
            concurrent,
            overlap.num_minutes()
        ));
    }
    let index = peers.map(|r| (r.item.id, r)).collect::<HashMap<_, _>>();
    let completion = row.item.blocks().map(|b| b.end).max();
    let mut stack = vec![row];
    let mut seen = HashSet::from([row.item.id]);
    let (mut active, mut ready, mut early) = (0, 0, 0);
    while let Some(r) = stack.pop() {
        for target in r.dependents.iter().filter_map(|id| index.get(id)) {
            if !seen.insert(target.item.id) {
                continue;
            }
            if target.item.status.is_active() {
                active += 1;
                if target.blocked_by == [row.item.id] && target.outside_blockers == Some(0) {
                    ready += 1;
                }
                if completion.is_some_and(|end| target.item.blocks().any(|b| b.start < end)) {
                    early += 1;
                }
            }
            stack.push(target);
        }
    }
    Ok(format!(
        "同归属未完成后续工作 {active} 项，其中仅等当前工作的有 {ready} 项，计划开始早于当前工作结束的有 {early} 项。"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::board;
    use chrono::TimeDelta;
    use mcbtodo_domain::workspace::TimeBlock;

    #[test]
    fn local_analysis_unions_overlaps_and_uses_the_latest_finish_in_any_order() {
        let mut rows = board().desk.view.rows.clone();
        let origin = "2026-12-19T00:00:00Z"
            .parse::<chrono::DateTime<Utc>>()
            .unwrap();
        let slot = |start, end| TimeBlock {
            start: origin + TimeDelta::minutes(start),
            end: origin + TimeDelta::minutes(end),
        };
        rows[0].item.block = Some(slot(0, 30));
        rows[0].item.extra_blocks = vec![slot(120, 150), slot(60, 90)];
        rows[0].dependents = vec![rows[1].item.id];
        rows[1].item.block = Some(slot(180, 240));
        rows[1].item.extra_blocks = vec![slot(135, 145)];
        let dep = analysis(&rows, &rows[0], &Performer::Agent(DEPENDENCIES.into())).unwrap();
        assert!(dep.contains("计划开始早于当前工作结束的有 1 项"), "{dep}");
        rows[1].item.extra_blocks.push(slot(20, 80));
        let mut peer = rows[1].clone();
        peer.item.id = Id::new_v4();
        peer.item.block = Some(slot(70, 94));
        peer.item.extra_blocks.clear();
        rows.push(peer.clone());
        peer.item.id = Id::new_v4();
        peer.item.home = Id::new_v4();
        peer.item.block = Some(slot(0, 150));
        rows.push(peer);
        let summary = analysis(&rows, &rows[0], &Performer::Agent(SCHEDULE.into())).unwrap();
        assert!(
            summary.contains("排期 90 分钟，同归属未完成工作中 2 项与之并行，共重叠 50 分钟"),
            "{summary}"
        );
    }
}
