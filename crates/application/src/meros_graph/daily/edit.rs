//! Resolve selectors and business decisions on the same locked snapshot
//! used for publication. Never trust a preview or a client's graph cache.
use super::*;
use mcbtodo_domain::{
    Availability, CalendarKind, Edit, EditReceipt, Occurrence,
    edit::parse_block,
    time::{DateTimeSpan, Span},
};
use mcbtodo_vault::{DailyEdit, WriteError};

impl MerosWorkUnitGraph {
    pub fn submit_edit(
        &self,
        root: impl AsRef<Path>,
        timezone: Tz,
        active: Option<(DateSpan, Id)>,
        edit: Edit,
    ) -> Result<super::super::CommandTicket<EditReceipt>, MerosGraphError> {
        self.submit_with_feedback(root, timezone, active, move |session, root| {
            session
                .publish_edit(root, timezone, |vault| decide(vault, edit))
                .map(|(receipt, obs)| (receipt, Some(obs)))
        })
    }
}

fn invalid(message: &'static str) -> WriteError {
    WriteError::InvalidDocument(DailyError::Invalid(message).into())
}
fn unique<'a>(
    target: &str,
    rows: impl Iterator<Item = (Id, &'a str)>,
    missing: &'static str,
) -> Result<Id, WriteError> {
    let id = target.parse::<Id>().ok();
    let mut matches = rows.filter(|(key, title)| id.map_or(*title == target, |id| id == *key));
    let first = matches
        .next()
        .ok_or_else(|| WriteError::InvalidDocument(DailyError::MissingEntry(missing).into()))?
        .0;
    if let Some((second, _)) = matches.next() {
        return Err(WriteError::InvalidDocument(
            DailyError::AmbiguousEntry(format!("{first}\n{second}")).into(),
        ));
    }
    Ok(first)
}
fn title(text: String) -> Result<String, WriteError> {
    crate::validate_markdown(&text, "").map_err(WriteError::InvalidDocument)?;
    Ok(text.trim().to_owned())
}
fn decide(vault: &Vault, edit: Edit) -> Result<DailyEdit, WriteError> {
    let select = |target: &str| {
        Index::select(vault, target, None).map_err(|e| WriteError::InvalidDocument(e.into()))
    };
    Ok(match edit {
        Edit::Create { .. } => {
            return Err(WriteError::InvalidDocument(anyhow::anyhow!(
                "create requires a scoped workspace plan"
            )));
        }
        Edit::Capture { title: text } => DailyEdit::Capture(title(text)?),
        Edit::Add {
            title: text,
            to,
            after,
        } => {
            let task = to
                .map(|target| {
                    unique(
                        &target,
                        vault.tasks().map(|d| (d.data.id, d.title.as_str())),
                        "No such parent task",
                    )
                })
                .transpose()?;
            let mut names = None;
            let mut deps = Vec::new();
            let mut seen = BTreeSet::new();
            for key in after {
                let id = Index::select(vault, &key, Some(&mut names))
                    .map_err(|e| WriteError::InvalidDocument(e.into()))?;
                if seen.insert(id) {
                    deps.push(id)
                }
            }
            DailyEdit::Add {
                title: title(text)?,
                task,
                deps,
            }
        }
        Edit::File { target, revision } => {
            let by_id = target.parse::<Id>().is_ok();
            let id = unique(
                &target,
                vault
                    .inbox_entries()
                    .filter(|d| d.data.project_id.is_none() || by_id)
                    .map(|d| (d.data.id, d.title.as_str())),
                "No matching inbox entry",
            )?;
            DailyEdit::File { id, revision }
        }
        Edit::Rename {
            target,
            revision,
            title: text,
        } => DailyEdit::Rename {
            id: select(&target)?,
            revision,
            title: title(text)?,
        },
        Edit::Dependency {
            target,
            revision,
            prerequisite,
            add,
        } => DailyEdit::Dependency {
            id: select(&target)?,
            revision,
            prerequisite: select(&prerequisite)?,
            add,
        },
        Edit::Reopen { target, revision } => DailyEdit::Reopen {
            id: select(&target)?,
            revision,
        },
        Edit::Undo {
            target,
            revision,
            proof,
        } => DailyEdit::Undo {
            id: select(&target)?,
            revision,
            proof,
            preview: false,
        },
        Edit::PreviewUndo { target, revision } => DailyEdit::Undo {
            id: select(&target)?,
            revision,
            proof: None,
            preview: true,
        },
        Edit::Unschedule {
            target,
            revision,
            remove,
        } => DailyEdit::Unschedule {
            id: select(&target)?,
            revision,
            remove,
        },
        Edit::Due {
            target,
            revision,
            date,
        } => {
            if date.is_some_and(|d| !(1..=9999).contains(&d.year())) {
                return Err(invalid("Expected YYYY-MM-DD"));
            }
            DailyEdit::Due {
                id: select(&target)?,
                revision,
                date,
            }
        }
        Edit::Schedule {
            target,
            revision,
            start,
            end,
            replace,
            preview,
        } => {
            let id = select(&target)?;
            let work = &vault.work_unit(id).unwrap().data;
            if matches!(
                work.status,
                WorkUnitStatus::Cancelled | WorkUnitStatus::Completed
            ) {
                return Err(invalid("Cannot schedule cancelled or completed work"));
            }
            let next = parse_block(&start, &end, vault.timezone())
                .map_err(|e| WriteError::InvalidDocument(anyhow::Error::msg(e)))?;
            let free = replace.is_some_and(|old| {
                work.time_blocks
                    .iter()
                    .any(|b| b.when == old && b.availability == Availability::Free)
            });
            let conflicts = if free {
                vec![]
            } else {
                conflicts(vault, id, replace, next).map_err(WriteError::InvalidDocument)?
            };
            DailyEdit::Schedule {
                id,
                revision,
                replace,
                next,
                conflicts,
                preview,
            }
        }
    })
}

fn conflicts(
    vault: &Vault,
    id: Id,
    old: Option<DateTimeSpan>,
    next: DateTimeSpan,
) -> anyhow::Result<Vec<mcbtodo_domain::CalendarItem>> {
    let tz = vault.timezone();
    let days = DateSpan::new(
        next.start().date_naive(),
        (next.end() - chrono::Duration::nanoseconds(1))
            .with_timezone(&tz)
            .date_naive(),
    )?;
    let mut result = Vec::new();
    for entry in vault.calendar_between(days)? {
        if !entry.busy {
            continue;
        }
        let overlaps = match entry.occurrence {
            Occurrence::Span(Span::DateTimeSpan(span)) => {
                if entry.kind == CalendarKind::TimeBlock && entry.id == id && Some(span) == old {
                    continue;
                }
                span.start() < next.end() && next.start() < span.end()
            }
            Occurrence::Span(Span::DateSpan(span)) => next.overlaps_dates(span, tz),
            Occurrence::Deadline(_) => false,
        };
        if overlaps {
            result.push(entry.into());
        }
    }
    Ok(result)
}
