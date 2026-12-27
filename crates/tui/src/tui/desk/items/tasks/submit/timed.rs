//! A reply and the publication of any draft returned by the Agent have
//! independent outcomes. The shared execution records receipt only.
use super::*;
#[cfg(test)]
use mcbtodo_client::desk::UnconfirmedPlan;
use mcbtodo_client::workspace::{Phase, WorkspaceError};

pub(super) fn dispatch(
    desk: &mut Desk,
    stop: &AtomicBool,
    receipt: &mut Option<Reply>,
    ask: impl FnOnce(&mut Desk) -> Result<()>,
    finish: impl FnOnce(&mut Desk) -> Result<()>,
) -> Result<()> {
    // The user may have pressed Esc during SDK start or readback, before
    // the Agent has a running turn which Desk::cancel_agent can interrupt.
    ensure!(
        !stop.load(Ordering::Acquire),
        "已取消提问，尚未发送。共享计时已开始，请按 T 核对并登记中止"
    );
    let plan_error = match ask(desk) {
        Ok(()) => None,
        Err(e) if crate::tui::desk::notice::uncertain_plan(&e).is_some() => Some(e),
        Err(e) => {
            use mcbtodo_client::desk::QuestionProgress;
            let message = match desk.question_progress() {
                QuestionProgress::NotSent => {
                    return Err(e.context("问题未发送，共享计时已开始，请按 T 核对执行"));
                }
                QuestionProgress::Unknown => "提问已发出，结果未知。请按 T 核对执行，勿重发",
                QuestionProgress::Received => "已收到回复，后续操作失败。请按 T 核对执行，勿重发",
            };
            *receipt = Some(Reply::Dispatched(message));
            return Err(e.context(message));
        }
    };
    // Keep this receipt even when the independent finish or publication
    // returns an error. A matching sent draft must not become unsent again.
    let completed = finish(desk);
    let message = match (plan_error.is_some(), &completed) {
        (false, Ok(())) => "已收到回复，执行已送审",
        (false, Err(_)) => "已收到回复，请核对执行记录，勿重复发送",
        (true, Ok(())) => "已收到回复，执行已送审，计划回执待核对，勿重复发送",
        (true, Err(_)) if desk.write_needs_refresh() => {
            "已收到回复，执行结束已保存，请刷新并核对计划，勿重复发送"
        }
        (true, Err(end)) => match end.downcast_ref::<WorkspaceError>().map(|e| e.phase) {
            Some(Phase::Rejected) => "已收到回复，执行结束被拒绝，请重读执行并核对计划，勿重复发送",
            Some(Phase::NotSent) => "已收到回复，执行结束未发送，请重读执行并核对计划，勿重复发送",
            _ => "已收到回复，计划回执待核对。执行结束未确认，请查看执行记录和回执，勿重复发送",
        },
    };
    *receipt = Some(Reply::Saved(message));
    if let Some(plan) = plan_error {
        return Err(plan.context(message));
    }
    completed
}

pub(super) fn finish(desk: &mut Desk, item: Id, run: Id) -> Result<()> {
    ensure!(
        desk.write_status() == WriteStatus::Ready,
        "已收到回复，请核对写入回执与执行中的工作，勿重复发送"
    );
    let user = desk.user_id();
    let update = RunUpdate::Receive {
        item,
        run,
        at: Utc::now(),
    };
    // Never carry the user's execution decision over to a later revision.
    let result = desk.update_runs(vec![update]);
    if desk.write_needs_refresh() {
        bail!("已收到回复，共享结束已保存，请刷新后核对执行，勿重复发送");
    }
    result?;
    ensure!(
        desk.write_status() == WriteStatus::Ready
            && work(desk, item).is_ok_and(|r| r
                .item
                .execution
                .runs
                .iter()
                .any(|v| v.id == run && v.started_by == user && v.can_deliver(user))),
        "已收到回复，尚未读回待复核状态，请核对原执行与回执，勿重复发送"
    );
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
pub(in crate::tui::desk::items::tasks) fn exercise_conflict(
    desk: &mut Desk,
    item: Id,
    writes: &std::sync::atomic::AtomicUsize,
) -> Result<()> {
    // Shared writes and conflict receipts go through the temporary resident.
    // The model reply is simulated and must never be sent a second time.
    for stopped in [true, false] {
        let run = begin(desk, &[item])?[0].1;
        let mut other = desk.independent_view();
        let before = writes.load(Ordering::SeqCst);
        let mut receipt = None;
        let error = dispatch(
            desk,
            &AtomicBool::new(false),
            &mut receipt,
            |_| {
                if stopped {
                    other.update_runs(vec![RunUpdate::Stop {
                        item,
                        run,
                        at: Utc::now(),
                        reason: "另一窗口已中止".into(),
                    }])?;
                } else {
                    other.execute(mcbtodo_client::desk::DeskAction::Add("并发新增".into()))?;
                }
                Err(UnconfirmedPlan { id: None }.into())
            },
            |desk| finish(desk, item, run),
        )
        .unwrap_err();
        ensure!(
            error.is::<UnconfirmedPlan>() && matches!(receipt, Some(Reply::Saved(_))),
            "{error:#}"
        );
        // One concurrent edit and one rejected finish, even if the concurrent
        // edit left this item untouched. A read cannot resend either one.
        desk.refresh()?;
        assert_eq!(writes.load(Ordering::SeqCst) - before, 2);
        assert_eq!(desk.view.cursor.seq, other.view.cursor.seq);
        let record = work(desk, item)?.item.execution.runs.last().unwrap();
        assert_eq!(record.id, run);
        if stopped {
            assert_eq!(record.status, RunStatus::Stopped);
        } else {
            assert_eq!(record.status, RunStatus::Running);
            // A new, explicit decision after inspecting the current run.
            finish(desk, item, run)?;
            assert_eq!(writes.load(Ordering::SeqCst) - before, 3);
            let record = work(desk, item)?.item.execution.runs.last().unwrap();
            assert_eq!(record.status, RunStatus::PendingReview);
            assert_eq!(desk.view.cursor.seq, other.view.cursor.seq + 1);
            assert!(record.can_deliver(desk.user_id()));
            let stopped_at = record.ended;
            let Operation::Update(share) =
                Decision::Deliver.operation(desk, item, "已核对的公开摘要")?
            else {
                unreachable!()
            };
            desk.update_runs(vec![share])?;
            let delivered = work(desk, item)?.item.execution.runs.last().unwrap();
            assert_eq!(delivered.result, "已核对的公开摘要");
            assert_eq!(delivered.ended, stopped_at);
            assert_eq!(
                delivered.agent_delivery,
                Some(mcbtodo_client::AgentDelivery::Shared)
            );
            assert!(Decision::Deliver.operation(desk, item, "重复发布").is_err());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::tests::board;

    #[test]
    fn cancellation_before_start_and_after_readback_never_sends_or_finishes() {
        let mut ui = board();
        let stop = AtomicBool::new(true);
        let item = ui.focus().unwrap();
        let op = Operation::Foreground(item, ui.desk.conversation_id(), "尚未发送".into(), vec![]);
        let Action::Send(Submission::Tasks(mut request)) = Request::send(&ui.desk, op) else {
            panic!()
        };
        let e = request.run_cancellable(&mut ui.desk, &stop).unwrap_err();
        assert!(e.to_string().contains("未开始计时"));
        let e = dispatch(
            &mut ui.desk,
            &stop,
            &mut request.reply,
            |_| panic!("cancelled ask"),
            |_| panic!("not received"),
        )
        .unwrap_err();
        assert!(e.to_string().contains("已开始"));
        assert!(request.reply.is_none());
    }

    #[test]
    fn contract_missing_plan_does_not_turn_an_unsent_finish_into_an_unknown_write() {
        use mcbtodo_client::{
            ClientError,
            workspace::{OperationEffect, Phase, WorkspaceError},
        };
        let mut ui = board();
        let mut receipt = None;
        let id = Id::new_v4();
        let error = dispatch(
            &mut ui.desk,
            &AtomicBool::new(false),
            &mut receipt,
            |_| Err(UnconfirmedPlan { id: Some(id) }.into()),
            |_| {
                Err(WorkspaceError {
                    phase: Phase::NotSent,
                    effect: OperationEffect::Receipt(id),
                    cause: ClientError::Unavailable,
                    scope: None,
                    request_id: Some(id),
                    plan_id: None,
                    code: None,
                    reason: None,
                }
                .into())
            },
        )
        .unwrap_err();
        assert!(error.is::<UnconfirmedPlan>());
        let Some(Reply::Saved(message)) = receipt else {
            panic!()
        };
        assert!(
            message.contains("已收到回复") && message.contains("结束未发送"),
            "{message}"
        );
    }

    #[test]
    fn only_known_replies_finish_and_do_not_hide_missing_plan_or_run_receipts() {
        let mut ui = board();
        let stop = AtomicBool::new(false);
        let mut receipt = None;
        let e = dispatch(
            &mut ui.desk,
            &stop,
            &mut receipt,
            |_| bail!("未收到返回"),
            |_| panic!("missing reply"),
        )
        .unwrap_err();
        assert!(e.to_string().contains("问题未发送"));
        assert!(receipt.is_none());
        for plan_pending in [false, true] {
            for finish_pending in [false, true] {
                let mut receipt = None;
                let mut finished = false;
                let result = dispatch(
                    &mut ui.desk,
                    &stop,
                    &mut receipt,
                    |_| {
                        if plan_pending {
                            return Err(UnconfirmedPlan { id: None }.into());
                        }
                        Ok(())
                    },
                    |_| {
                        finished = true;
                        ensure!(!finish_pending, "结束未确认");
                        Ok(())
                    },
                );
                assert!(finished && matches!(receipt, Some(Reply::Saved(_))));
                assert_eq!(result.is_ok(), !plan_pending && !finish_pending);
                if let Err(error) = result {
                    assert_eq!(error.is::<UnconfirmedPlan>(), plan_pending);
                    assert_eq!(error.to_string().contains("结束未确认"), finish_pending);
                }
            }
        }
    }
}
