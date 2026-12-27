//! Public workspace facts only. A diagnostic or a cause alone cannot tell
//! the terminal whether the server accepted a write.
use mcbtodo_client::{
    ClientError, FailureReason,
    desk::{Desk, QuestionProgress, UnconfirmedPlan, WriteStatus},
    workspace::{OperationEffect, Phase, WorkspaceError},
};

pub(super) fn cause(error: ClientError) -> &'static str {
    use ClientError::*;
    match error {
        Reason(reason) => match reason {
            FailureReason::StalePlanProof => "计划证明已过期，请重读计划并核对差异",
            FailureReason::StaleVersion => "版本已变化，请刷新并核对修改",
            FailureReason::PlanDecided => "计划已有决定，请查看最新状态",
            FailureReason::PlanBlocked => "计划有阻断项，请按 v 查看并调整",
            FailureReason::PlanRequired => "请通过共享计划复核此操作",
            FailureReason::PlanTimezoneMismatch => "请切回起草时的时区调整计划",
        },
        Unavailable => "工作区服务不可用，请检查连接",
        Timeout => "等待响应超时",
        UpgradeRequired => "工作区需要升级，请先核对原库和新副本位置",
        Incompatible => "请核对客户端和服务版本",
        Authentication => "请检查登录状态",
        PermissionDenied => "请核对当前范围的操作权限",
        RootChanged => "工作区或世代已变化，请重新选择工作区",
        ContextMismatch => "请核对账号、范围和当前视图",
        Conflict => "工作区已变化，请刷新并核对",
        InvalidRequest => "请核对操作和输入",
        ReceiptUnavailable => "暂无可见回执，原请求仍可能生效",
        ReplyTooLarge => "响应超出大小限制",
        InvalidResponse => "未能核实服务响应",
        _ => "请核对工作区和操作条件",
    }
}

pub(super) fn uncertain_plan(error: &anyhow::Error) -> Option<UnconfirmedPlan> {
    if let Some(e) = error.downcast_ref::<WorkspaceError>() {
        return (e.recovery() == Some(OperationEffect::Plan))
            .then_some(UnconfirmedPlan { id: e.plan_id });
    }
    error.downcast_ref::<UnconfirmedPlan>().copied()
}

pub(super) fn question(error: &anyhow::Error, progress: QuestionProgress) -> String {
    match progress {
        QuestionProgress::NotSent => message(error),
        QuestionProgress::Unknown => {
            "提问已发出，结果未知，勿重发。请先核对会话、工具和执行".into()
        }
        QuestionProgress::Received
            if error.is::<WorkspaceError>()
                || error.is::<UnconfirmedPlan>()
                || error.is::<ClientError>() =>
        {
            format!("已收到回复，勿重复发送 · 后续操作{}", message(error))
        }
        QuestionProgress::Received => "已收到回复，勿重复发送。请核对计划与执行记录".into(),
    }
}

pub(in crate::tui) fn message(error: &anyhow::Error) -> String {
    let Some(e) = error.downcast_ref::<WorkspaceError>() else {
        if let Some(plan) = error.downcast_ref::<UnconfirmedPlan>() {
            return plan.to_string();
        }
        if let Some(&reason) = error.downcast_ref::<ClientError>() {
            return cause(reason).into();
        }
        if error.is::<std::io::Error>() {
            return "本机读写异常，请检查连接和权限并核对操作结果".into();
        }
        // Local form validation supplies its own guidance. Never expand the chain.
        return error.to_string();
    };
    let reason = cause(e.reason.map_or(e.cause, ClientError::Reason));
    match e.phase {
        Phase::NotSent => format!("未发送 · {reason}"),
        Phase::Rejected => format!("已拒绝 · {reason}"),
        Phase::ReadFailed => format!("读取失败 · {reason}"),
        Phase::Unknown => {
            let action = match e.effect {
                OperationEffect::Receipt(id) => format!("按原身份核对回执 {id}"),
                OperationEffect::Plan => e.plan_id.map_or_else(
                    || "在原范围用 /plan 核对计划列表".into(),
                    |id| format!("在原范围用 /plan {id} 核对计划"),
                ),
                OperationEffect::Administration => "按原身份重读成员、授权和管理状态".into(),
                OperationEffect::ReadOnly => "请重读工作区".into(),
            };
            format!("结果未知，勿重发 · {action} · {reason}")
        }
    }
}

pub(super) fn pending(reason: Option<ClientError>) -> &'static str {
    match reason {
        Some(ClientError::Timeout) => "响应超时，等待或重连后核对回执",
        Some(ClientError::ReplyTooLarge) => "响应超出大小限制，请单独核对回执",
        Some(ClientError::InvalidResponse) => "响应未通过核验，请核对原回执",
        _ => "正在核对原请求回执",
    }
}

pub(super) fn write(desk: &Desk) -> String {
    match desk.write_status() {
        WriteStatus::Ready => "写入回执  没有待核对的请求".into(),
        WriteStatus::SavedAwaitingRefresh => "写入已保存，请刷新视图，勿重复提交".into(),
        WriteStatus::Pending(p) => format!(
            "结果未知，勿重发 · {}\n请求待核对  {}",
            pending(desk.pending_reason()),
            p.id()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::{
        DeskAction, Submission, Update,
        tests::{board, screen},
    };
    use mcbtodo_domain::Id;

    #[test]
    fn contract_only_an_unknown_write_offers_its_original_recovery_action() {
        let id = Id::new_v4();
        for (phase, effect, expected) in [
            (Phase::Rejected, OperationEffect::Plan, "已拒绝"),
            (Phase::NotSent, OperationEffect::Receipt(id), "未发送"),
            (Phase::ReadFailed, OperationEffect::ReadOnly, "读取失败"),
            (Phase::Unknown, OperationEffect::Receipt(id), "核对回执"),
            (Phase::Unknown, OperationEffect::Plan, "/plan"),
            (Phase::Unknown, OperationEffect::Administration, "管理状态"),
        ] {
            let mut ui = board();
            let error = WorkspaceError {
                phase,
                effect,
                cause: ClientError::Timeout,
                scope: Some(ui.desk.scope),
                code: None,
                plan_id: Some(id),
                request_id: Some(id),
                reason: (phase == Phase::Rejected).then_some(FailureReason::StalePlanProof),
            };
            ui.receive(Update {
                feedback: None,
                version: 1,
                desk: ui.desk.clone(),
                reply: Some(Submission::Control(DeskAction::Confirm)),
                error: Some(anyhow::Error::new(error).context("PRIVATE · stale version / secret")),
            });
            let text = screen(&ui, 178, 26);
            assert!(
                text.contains(expected) && !text.contains("PRIVATE"),
                "{text}"
            );
            assert_eq!(text.contains("勿重发"), phase == Phase::Unknown);
            assert_eq!(text.contains("计划证明已过期"), phase == Phase::Rejected);
            assert_eq!(
                text.contains(&id.to_string()),
                phase == Phase::Unknown
                    && matches!(effect, OperationEffect::Plan | OperationEffect::Receipt(_))
            );
            assert_eq!(
                ui.plan_warning.is_some(),
                phase == Phase::Unknown && effect == OperationEffect::Plan
            );
        }
    }
}
