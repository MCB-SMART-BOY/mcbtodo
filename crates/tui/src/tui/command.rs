use chrono::{DateTime, NaiveDate};
use mcbtodo_domain::{DependencyOperation, WorkItemDependencyEdit, WorkItemPlanningEdit};

use super::{View, creation::Kind, daily, registry::CommandId};

/// An intentional terminal action, independent of the key or text that invokes it.
pub(super) enum Command {
    Quit,
    Reload,
    Edit,
    EditDeadline,
    Daily(daily::Kind, String),
    Review,
    Workbench,
    Plans,
    Why,
    Today,
    Date(NaiveDate),
    Help,
    Settings,
    Search(String),
    Registered(CommandId),
    OpenMenu(CommandId),
    OpenPrompt,
    ToggleSelect,
    CalendarOpen,
    CalendarPane,
    Navigate(CommandId),
    View(View),
    Workspace(CommandId),
    Timer(TimerCommand),
    Create(Kind),
    CreateIndependentWorkItem,
    EditWorkItemPlanning(WorkItemPlanningEdit),
    EditWorkItemDependency(WorkItemDependencyEdit),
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
            return result.map(Self::Registered);
        }
        if matches!(parts.as_slice(), ["inbox", "file"]) {
            return Ok(Self::Daily(daily::Kind::File, String::new()));
        }
        if matches!(parts.as_slice(), ["inbox", _, ..]) {
            return Ok(Self::Daily(
                daily::Kind::Capture,
                input.trim()["inbox".len()..].trim().to_owned(),
            ));
        }
        if matches!(parts.as_slice(), ["edit", _, ..]) {
            return Ok(Self::Daily(
                daily::Kind::Rename,
                input.trim()["edit".len()..].trim().to_owned(),
            ));
        }
        if let Some(verb) = parts.first()
            && let Some(kind) = daily::Kind::parse(verb)
        {
            let value = input.trim()[verb.len()..].trim();
            if !value.is_empty() && !kind.has_value() {
                return Err(format!("Use :{verb} on the selected row"));
            }
            return Ok(Self::Daily(kind, value.to_owned()));
        }
        match parts.as_slice() {
            ["date", value] => mcbtodo_client::parse_day(value).map(Self::Date),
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
            [
                "work-item" | "workitem",
                operation @ ("add-dependency" | "remove-dependency"),
                id,
            ] => Ok(Self::EditWorkItemDependency(WorkItemDependencyEdit {
                operation: if *operation == "add-dependency" {
                    DependencyOperation::Add
                } else {
                    DependencyOperation::Remove
                },
                prerequisite_id: id.parse().map_err(|_| "Enter a prerequisite UUID")?,
            })),
            [
                "work-item" | "workitem",
                "add-dependency" | "remove-dependency",
                ..,
            ] => Err("Usage: work-item add-dependency|remove-dependency PREREQUISITE_UUID".into()),
            ["work-item" | "workitem", _] => Err(
                "Usage: work-item complete|reopen|cancel|estimate MINUTES|plan START END|evidence|history"
                    .into(),
            ),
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

    #[cfg(all(test, unix))]
    pub(super) fn registry_id(&self) -> Option<CommandId> {
        match self {
            Self::Registered(id) => Some(*id),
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
