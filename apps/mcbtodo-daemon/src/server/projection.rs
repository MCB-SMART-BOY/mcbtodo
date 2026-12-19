//! Validate request parameters before consuming watch evidence. Evaluation
//! borrows one verified workspace and returns only the requested rows.
use super::*;
use mcbtodo_application::{
    project_calendar_in_timezone,
    work_query::{self, QueryContext, ValidatedQuery},
};
use mcbtodo_domain::{CalendarItem, DependencyOperation};
use mcbtodo_vault::Vault;
use std::{collections::BTreeSet, os::unix::ffi::OsStrExt};

pub(super) enum Projection {
    Calendar(DateSpan, Tz),
    Combined(DateSpan, Tz),
    Work(Box<ValidatedQuery>, QueryContext),
    Outline,
    Inbox,
    Deadline(Uuid),
    Document(Uuid),
    History(Uuid),
    Evidence(Uuid),
    Dependency(Uuid, BTreeSet<Uuid>, DependencyOperation),
}

impl Projection {
    pub(super) fn prepare(request: Request) -> Result<Self> {
        let zone = |s: &str| {
            s.parse::<Tz>()
                .map_err(|_| anyhow::anyhow!("expected an IANA timezone"))
        };
        Ok(match request {
            Request::Calendar {
                start,
                through,
                timezone,
            }
            | Request::CalendarStream {
                start,
                through,
                timezone,
            } => {
                let (window, tz) =
                    calendar_window(start, through, &timezone).map_err(anyhow::Error::msg)?;
                Self::Calendar(window, tz)
            }
            Request::QueryWorkItems {
                timezone,
                as_of,
                preset,
                query_json,
            } => Self::Work(
                Box::new(work_query::parse(preset.as_deref(), query_json.as_deref())?),
                QueryContext::new(zone(&timezone)?, as_of)?,
            ),
            Request::Outline { timezone } => {
                zone(&timezone)?;
                Self::Outline
            }
            Request::Inbox => Self::Inbox,
            Request::DocumentSource { id } => Self::Document(id),
            Request::DeadlineContext { id } => Self::Deadline(id),
            Request::WorkItemHistory { item_id } => Self::History(item_id),
            Request::WorkItemEvidence { item_id } => Self::Evidence(item_id),
            Request::PreviewWorkUnitDependencyChange {
                target,
                sources,
                operation,
                timezone,
            } => {
                zone(&timezone)?;
                Self::Dependency(target, sources, operation)
            }
            _ => anyhow::bail!("expected workspace projection"),
        })
    }

    #[cfg(feature = "meros-graph")]
    pub(super) fn window(&self) -> Option<(DateSpan, Tz)> {
        match self {
            Self::Calendar(window, tz) => Some((*window, *tz)),
            _ => None,
        }
    }

    pub(super) fn evaluate(self, vault: &Vault) -> Response {
        let missing = |message: String| Response::Error {
            code: ErrorCode::NotFound,
            message,
        };
        match self {
            Self::Calendar(window, tz) => {
                calendar_response(project_calendar_in_timezone(vault, window, tz))
            }
            // A one-off timezone or a minimal build needs all rows but
            // can still borrow the workspace that drives local subscribers.
            Self::Combined(window, tz) => {
                let calendar = match project_calendar_in_timezone(vault, window, tz) {
                    Ok(items) => items,
                    Err(error) => return failed("calendar", error),
                };
                let graph = mcbtodo_application::project_work_unit_graph(vault);
                let outline = mcbtodo_application::project_outline(vault);
                Response::Views {
                    base: None,
                    version: Uuid::new_v4(),
                    rows: mcbtodo_protocol::view_rows(
                        graph.nodes.into_iter().enumerate().collect(),
                        outline.into_iter().enumerate().collect(),
                        Some(calendar),
                    ),
                    more: false,
                }
            }
            Self::Work(query, context) => {
                match work_query::query_work_items(vault, &query, context)
                    .and_then(|page| Ok(serde_json::from_slice(page.json())?))
                {
                    Ok(page) => Response::WorkItemQuery { page },
                    Err(error)
                        if error.is::<work_query::InvalidDateRange>()
                            || error.is::<work_query::ResultTooLarge>() =>
                    {
                        Response::Error {
                            code: ErrorCode::InvalidRequest,
                            message: error.to_string(),
                        }
                    }
                    Err(error) => failed("WorkItem query", error),
                }
            }
            Self::Outline => Response::Outline {
                items: mcbtodo_application::project_outline(vault),
                more: false,
            },
            Self::Inbox => Response::Inbox {
                items: mcbtodo_application::project_inbox(vault),
                more: false,
            },
            Self::Document(id) => match vault.source(id) {
                Some(path) => Response::DocumentSource {
                    unix_path: path.as_os_str().as_bytes().to_vec(),
                },
                None => missing(format!("No source document for {id}")),
            },
            Self::Deadline(id) => match mcbtodo_application::deadline_edit_context(vault, id) {
                Some(context) => Response::DeadlineContext {
                    revision: context.revision.digest(),
                    deadline: context.deadline,
                },
                None => missing("Selection does not support deadlines".into()),
            },
            Self::Evidence(id) => {
                match mcbtodo_application::work_item_evidence_in_snapshot(vault, id) {
                    Some(item) => Response::WorkItemEvidence(item),
                    None => missing(format!("WorkItem {id} was not found")),
                }
            }
            Self::History(item_id) => match vault.work_item_history(item_id) {
                Ok(Some(items)) => Response::WorkItemHistory {
                    item_id,
                    items,
                    more: false,
                },
                Ok(None) => missing(format!("Native WorkItem {item_id} was not found")),
                Err(error) => failed("WorkItem history", error),
            },
            Self::Dependency(target, sources, operation) => {
                match mcbtodo_application::preview_work_unit_dependency_change(
                    vault, target, &sources, operation,
                ) {
                    Ok(edit) => Response::WorkUnitDependencyPreview(edit),
                    Err(error) => Response::Error {
                        code: ErrorCode::InvalidRequest,
                        message: error.to_string(),
                    },
                }
            }
        }
    }
}

pub(super) fn calendar_response(result: Result<Vec<CalendarItem>>) -> Response {
    match result {
        Ok(items) => Response::Calendar { items },
        Err(error) => failed("calendar", error),
    }
}

fn failed(label: &str, error: anyhow::Error) -> Response {
    eprintln!("mcbtodo-daemon: {label}: {error:#}");
    Response::Error {
        code: ErrorCode::Internal,
        message: format!("could not load {label} from the default Vault; check the daemon log"),
    }
}
