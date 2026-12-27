use super::*;
use crate::{planning::PlanRequest, workspace::access::Right};

fn request() -> Request {
    Request {
        request_id: Id::new_v4(),
        base: Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 0,
            digest: String::new(),
        },
        actions: vec![],
    }
}

fn scoped(operation: Command) -> Command {
    Command::Scoped {
        scope: Id::new_v4(),
        operation: Box::new(operation),
    }
}

fn check(command: Command, access: AccessRequirement, effect: OperationEffect) {
    let policy = command.policy();
    assert_eq!(policy.access, access);
    assert_eq!(policy.effect, effect);
    assert_eq!(
        policy.effect.is_write(),
        effect != OperationEffect::ReadOnly
    );
}

#[test]
fn a_preview_requires_write_authority_but_cannot_commit() {
    use AccessRequirement::*;
    use OperationEffect::*;
    let request = request();
    let id = request.request_id;
    let daily = |preview| Command::Daily {
        request: request.clone(),
        timezone: "UTC".into(),
        preview,
        confirm: None,
    };
    check(scoped(daily(true)), Scope(Right::Write), ReadOnly);
    check(daily(false), Scope(Right::Write), Receipt(id));
    check(
        Command::Receipt { request_id: id },
        Scope(Right::Read),
        ReadOnly,
    );
    check(Command::Apply(request.clone()), RootManagement, Receipt(id));
    check(
        scoped(Command::Apply(request)),
        Scope(Right::Write),
        Receipt(id),
    );
}

#[test]
fn access_and_recovery_follow_the_operation_inside_each_family() {
    use AccessRequirement::{Authenticated, Management, RootManagement, Scope};
    use OperationEffect::*;
    let req = request();
    let id = req.request_id;
    let plan = |request| Command::Plan {
        timezone: "UTC".into(),
        request,
    };
    check(Command::Whoami, Authenticated, ReadOnly);
    check(scoped(Command::Capabilities), Authenticated, ReadOnly);
    check(Command::ScopeNotes, Scope(Right::Notes), ReadOnly);
    check(
        scoped(Command::Week {
            timezone: "UTC".into(),
            date: None,
        }),
        Scope(Right::Read),
        ReadOnly,
    );
    check(
        plan(PlanRequest::DraftFromNotes {
            source: "bound".into(),
            edits: vec![],
            basis: Box::new(crate::planning::PlanBasis {
                scope: id,
                scope_revision: 1,
                notes: vec![],
                omitted: 0,
            }),
        }),
        Scope(Right::Draft),
        Plan,
    );
    check(Command::Show, RootManagement, ReadOnly);
    check(plan(PlanRequest::List), Scope(Right::Read), ReadOnly);
    check(
        plan(PlanRequest::Draft {
            source: "test".into(),
            edits: vec![],
        }),
        Scope(Right::Draft),
        Plan,
    );
    check(
        plan(PlanRequest::Undo {
            id,
            proof: String::new(),
        }),
        Scope(Right::Decide),
        Plan,
    );
    check(Command::Admin(Admin::Grants), Scope(Right::Read), ReadOnly);
    check(Command::Admin(Admin::Users), Management, ReadOnly);
    check(
        Command::Admin(Admin::Close { id }),
        Management,
        Administration,
    );
    check(
        scoped(Command::AdminAt {
            base: req.base.clone(),
            operation: Admin::Revoke { id },
        }),
        Scope(Right::Delegate),
        Administration,
    );
    check(
        Command::Manage {
            request_id: id,
            base: req.base,
            edit: super::Management::Batch(vec![]),
        },
        Management,
        Receipt(id),
    );
    assert!(matches!(
        scoped(scoped(Command::Whoami)).policy().access,
        AccessRequirement::Invalid(_)
    ));
}

#[test]
fn assigned_runs_require_write_and_only_submission_may_commit() {
    use AccessRequirement::Scope;
    use OperationEffect::{ReadOnly, Receipt};
    let Request {
        request_id, base, ..
    } = request();
    let item = Id::new_v4();
    let run = Id::new_v4();
    check(
        scoped(Command::RunStatus { item }),
        Scope(Right::Write),
        ReadOnly,
    );
    check(
        scoped(Command::RunReceipt {
            item,
            request_id,
            run,
            operation: RunOperation::Start,
        }),
        Scope(Right::Write),
        ReadOnly,
    );
    check(
        scoped(Command::SubmitRun {
            item,
            request_id,
            base,
            run,
            action: AssignedRun::Start,
        }),
        Scope(Right::Write),
        Receipt(request_id),
    );
}
