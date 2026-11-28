use chrono::{DateTime, NaiveDate};
use mcbtodo_domain::{DependencyOperation, WorkItemPlanningEdit, WorkItemStatus};

use super::{View, creation::Kind, registry::CommandId};

/// An intentional terminal action, independent of the key or text that invokes it.
pub(super) enum Command {
    Quit,
    Reload,
    Edit,
    EditDeadline,
    Today,
    Date(NaiveDate),
    Help,
    Settings,
    Search(String),
    Proposals,
    Proposal(ProposalCommand),
    View(View),
    Timer(TimerCommand),
    Create(Kind),
    CreateIndependentWorkItem,
    SetWorkItemStatus(WorkItemStatus),
    EditWorkItemPlanning(WorkItemPlanningEdit),
    WorkItemEvidence,
    WorkQuery(super::work_query::Request),
    WorkBatch(super::work_item_batch::BatchCommand),
    SavedView(super::saved_views::Command),
    TimeBlock,
    GraphDependencies(DependencyOperation),
    Workflow(WorkflowCommand),
}

impl Command {
    pub(super) fn parse(input: &str) -> Result<Self, String> {
        let (head, tail) = super::work_query::split(input);
        if head == "work-query" {
            return super::work_query::Request::parse(tail).map(Self::WorkQuery);
        }
        if head == "work-search" {
            return super::work_query::Request::search(tail).map(Self::WorkQuery);
        }
        if head == "work-batch" {
            return super::work_item_batch::parse(tail).map(Self::WorkBatch);
        }
        if head == "saved-view" {
            return super::saved_views::Command::parse(tail).map(Self::SavedView);
        }
        let parts = input.split_whitespace().collect::<Vec<_>>();
        if let Some(result) = super::registry::parse_command_line(parts.as_slice()) {
            return result.map(Self::from_registry_id);
        }
        match parts.as_slice() {
            ["q" | "quit"] => Ok(Self::Quit),
            ["reload"] => Ok(Self::Reload),
            ["edit"] => Ok(Self::Edit),
            ["deadline"] => Ok(Self::EditDeadline),
            ["today"] => Ok(Self::Today),
            ["date", value] => mcbtodo_client::parse_day(value).map(Self::Date),
            ["help" | "?"] => Ok(Self::Help),
            ["settings"] => Ok(Self::Settings),
            ["search", query @ ..] if !query.is_empty() => Ok(Self::Search(query.join(" "))),
            ["graph", "add-dependency"] => Ok(Self::GraphDependencies(DependencyOperation::Add)),
            ["graph", "remove-dependency"] => {
                Ok(Self::GraphDependencies(DependencyOperation::Remove))
            }
            ["graph", ..] if parts.len() > 1 => {
                Err("Usage: graph add-dependency|remove-dependency".into())
            }
            ["workflow", "refresh"] => Ok(Self::Workflow(WorkflowCommand::Refresh)),
            ["workflow", "older"] => Ok(Self::Workflow(WorkflowCommand::Older)),
            ["workflow", "trace"] => Ok(Self::Workflow(WorkflowCommand::Trace)),
            ["workflow", "approve"] => {
                Ok(Self::Workflow(WorkflowCommand::Review { approved: true }))
            }
            ["workflow", "reject"] => {
                Ok(Self::Workflow(WorkflowCommand::Review { approved: false }))
            }
            ["workflow", "step", direction] => {
                let step = match *direction {
                    "previous" => TraceStep::Previous,
                    "next" => TraceStep::Next,
                    "refresh" => TraceStep::Refresh,
                    _ => return Err("Usage: workflow step previous|next|refresh".into()),
                };
                Ok(Self::Workflow(WorkflowCommand::Step(step)))
            }
            ["workflow", ..] if parts.len() > 1 => {
                Err("Usage: workflow refresh|older|trace|approve|reject|step".into())
            }
            ["time-block"] | ["create", "time-block"] => Ok(Self::TimeBlock),
            ["reminder"] | ["create", "reminder"] => Ok(Self::Create(Kind::Reminder)),
            ["create", "project"] => Ok(Self::Create(Kind::Project)),
            ["create", "task"] => Ok(Self::Create(Kind::Task)),
            ["create", "work-item" | "workitem"] => Ok(Self::Create(Kind::WorkItem)),
            ["create", "work-item" | "workitem", "root"] => Ok(Self::CreateIndependentWorkItem),
            ["work-item" | "workitem", "estimate", "clear"] => Ok(Self::EditWorkItemPlanning(
                WorkItemPlanningEdit::ClearEstimate,
            )),
            ["work-item" | "workitem", "estimate", minutes] => {
                let minutes = minutes
                    .parse()
                    .map_err(|_| "Enter positive whole minutes")?;
                Ok(Self::EditWorkItemPlanning(
                    WorkItemPlanningEdit::SetEstimate { minutes },
                ))
            }
            ["work-item" | "workitem", "plan", "clear"] => {
                Ok(Self::EditWorkItemPlanning(WorkItemPlanningEdit::ClearPlan))
            }
            ["work-item" | "workitem", "plan", start, end] => {
                let parse = |value| {
                    DateTime::parse_from_rfc3339(value)
                        .map_err(|_| "Use RFC 3339 plan endpoints with explicit offsets")
                };
                Ok(Self::EditWorkItemPlanning(WorkItemPlanningEdit::SetPlan {
                    start: parse(start)?,
                    end: parse(end)?,
                }))
            }
            ["work-item" | "workitem", "evidence"] => Ok(Self::WorkItemEvidence),
            ["work-item" | "workitem", operation] => {
                let status = match *operation {
                    "complete" => WorkItemStatus::Completed,
                    "reopen" => WorkItemStatus::Todo,
                    "cancel" => WorkItemStatus::Cancelled,
                    _ => return Err("Usage: work-item complete|reopen|cancel|estimate MINUTES|plan START END|evidence".into()),
                };
                Ok(Self::SetWorkItemStatus(status))
            }
            ["create", "event"] => Ok(Self::Create(Kind::Event)),
            ["create", "deadline"] => Ok(Self::Create(Kind::Deadline)),
            ["create", ..] => Err(
                "Usage: create project|task|work-item|event|deadline|reminder|time-block".into(),
            ),
            ["timer", operation] => match *operation {
                "status" => Ok(Self::Timer(TimerCommand::Status)),
                "start" => Ok(Self::Timer(TimerCommand::Start)),
                "pause" => Ok(Self::Timer(TimerCommand::Pause)),
                "stop" => Ok(Self::Timer(TimerCommand::Stop)),
                _ => Err("Usage: timer status|start|pause|stop".into()),
            },
            ["view", view] | [view] => View::from_name(view).map(Self::View).ok_or_else(|| {
                let names = View::ALL.map(View::saved_name).join("|");
                format!("Usage: view {names}")
            }),
            _ => Err("Type :help for available commands".into()),
        }
    }

    pub(super) fn from_registry_id(id: CommandId) -> Self {
        match id {
            CommandId::ProposalOpen => Self::Proposals,
            CommandId::ProposalRefresh => Self::Proposal(ProposalCommand::Refresh),
            CommandId::ProposalReview => Self::Proposal(ProposalCommand::Review),
            CommandId::ProposalApprove => Self::Proposal(ProposalCommand::Approve),
            CommandId::ProposalReject => Self::Proposal(ProposalCommand::Reject),
        }
    }

    pub(super) fn registry_id(&self) -> Option<CommandId> {
        match self {
            Self::Proposals => Some(CommandId::ProposalOpen),
            Self::Proposal(ProposalCommand::Refresh) => Some(CommandId::ProposalRefresh),
            Self::Proposal(ProposalCommand::Review) => Some(CommandId::ProposalReview),
            Self::Proposal(ProposalCommand::Approve) => Some(CommandId::ProposalApprove),
            Self::Proposal(ProposalCommand::Reject) => Some(CommandId::ProposalReject),
            _ => None,
        }
    }
}

pub(super) enum TimerCommand {
    Status,
    Start,
    Pause,
    Stop,
}

pub(super) enum ProposalCommand {
    Refresh,
    Review,
    Approve,
    Reject,
}

pub(super) enum WorkflowCommand {
    Refresh,
    Older,
    Trace,
    Review { approved: bool },
    Step(TraceStep),
}

pub(super) enum TraceStep {
    Previous,
    Next,
    Refresh,
}
