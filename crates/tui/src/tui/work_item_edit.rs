use std::{num::NonZeroU32, path::Path};

use chrono::DateTime;
use crossterm::event::KeyCode;
use mcbtodo_client::daemon_client::WriteFailure;
use mcbtodo_client::markdown_local::work_query::QueryRow;
use mcbtodo_domain::{
    Id, WorkItemFieldEdit, WorkItemPatch, WorkItemPlan, WorkItemSource, WorkItemStatus,
    time::{Deadline, ZonedMoment},
};
use mcbtodo_platform::WorkspacePaths;

use super::{
    Action, Overlay, State, Workspace,
    undo::{Mutation, UndoEntry},
};

const MAX_VALUE_BYTES: usize = mcbtodo_client::markdown_local::work_query::MAX_RESULT_BYTES;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Priority,
    Tags,
    Deadline,
    Estimate,
    Start,
    End,
}

impl Field {
    fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::Title => ("Title", "Single line"),
            Self::Priority => ("Priority", "low / normal / high / urgent"),
            Self::Tags => ("Tags", "JSON array of strings · [] clears"),
            Self::Deadline => ("Deadline", "YYYY-MM-DD / RFC3339 · blank clears"),
            Self::Estimate => ("Estimate", "Positive minutes · blank clears"),
            Self::Start => ("Plan start", "RFC3339 · blank both to clear"),
            Self::End => ("Plan end", "RFC3339 · blank both to clear"),
        }
    }
}

struct Entry {
    field: Field,
    original: String,
    value: String,
}

pub(super) struct Form {
    id: Id,
    revision: String,
    title: String,
    entries: Vec<Entry>,
    selected: usize,
    feedback: String,
    original: WorkItemPatch,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Submission {
    id: Id,
    revision: String,
    patch: WorkItemPatch,
    inverse: WorkItemPatch,
}

pub(super) struct Model<'a> {
    pub(super) title: &'a str,
    pub(super) label: &'static str,
    pub(super) help: &'static str,
    pub(super) value: &'a str,
    pub(super) feedback: &'a str,
    pub(super) position: (usize, usize),
}

impl Form {
    pub(super) fn new(row: &QueryRow) -> Result<Self, &'static str> {
        if row.status == WorkItemStatus::Archived {
            return Err("Archived WorkItem is read-only");
        }
        let mut entries = Vec::new();
        let mut add = |field, value: String| {
            entries.push(Entry {
                field,
                original: value.clone(),
                value,
            });
        };
        add(Field::Title, row.title.clone());
        add(
            Field::Priority,
            format!("{:?}", row.priority).to_ascii_lowercase(),
        );
        add(
            Field::Tags,
            serde_json::to_string(&row.tags).expect("serializing string tags"),
        );
        add(
            Field::Deadline,
            match row.deadline {
                Some(Deadline::Date { value }) => value.to_string(),
                Some(Deadline::DateTime(moment)) => moment.fixed_offset().to_rfc3339(),
                None => String::new(),
            },
        );
        if row.source != WorkItemSource::LegacyTask {
            add(
                Field::Estimate,
                row.estimated_minutes
                    .map_or_else(String::new, |n| n.to_string()),
            );
        }
        let mut feedback = String::new();
        if row.source == WorkItemSource::Native {
            match (row.planned_start, row.planned_end) {
                (start, end) if start.is_some() == end.is_some() => {
                    let text = |value: Option<DateTime<chrono::FixedOffset>>| {
                        value.map_or_else(String::new, |instant| instant.to_rfc3339())
                    };
                    add(Field::Start, text(start));
                    add(Field::End, text(end));
                }
                _ => feedback = "Plan requires a complete query record".into(),
            }
        }
        Ok(Self {
            id: row.id,
            revision: row.revision.clone(),
            title: row.title.clone(),
            entries,
            selected: 0,
            feedback,
            original: WorkItemPatch {
                title: Some(row.title.clone()),
                priority: Some(row.priority),
                tags: Some(row.tags.clone()),
                deadline: original_field(row.deadline),
                estimate: original_field(row.estimated_minutes.and_then(NonZeroU32::new)),
                plan: original_field(
                    row.planned_start
                        .zip(row.planned_end)
                        .map(|(start, end)| WorkItemPlan { start, end }),
                ),
            },
        })
    }

    pub(super) fn model(&self) -> Model<'_> {
        let entry = &self.entries[self.selected];
        let (label, help) = entry.field.labels();
        Model {
            title: &self.title,
            label,
            help,
            value: &entry.value,
            feedback: &self.feedback,
            position: (self.selected + 1, self.entries.len()),
        }
    }

    fn changed(&self, field: Field) -> Option<&str> {
        self.entries.iter().find_map(|entry| {
            (entry.field == field && entry.value != entry.original).then_some(entry.value.as_str())
        })
    }

    fn submission(&self, timezone: chrono_tz::Tz) -> Result<Submission, String> {
        use WorkItemFieldEdit::{Clear, Set};
        let parse_time = |value| {
            DateTime::parse_from_rfc3339(value)
                .map_err(|_| "Use RFC3339 timestamps with explicit offsets".to_owned())
        };
        let title = self.changed(Field::Title).map(str::to_owned);
        let priority = self
            .changed(Field::Priority)
            .map(|text| {
                serde_json::from_value(serde_json::Value::String(text.to_owned()))
                    .map_err(|_| "Use low, normal, high or urgent".to_owned())
            })
            .transpose()?;
        let tags = self
            .changed(Field::Tags)
            .map(|text| {
                serde_json::from_str(text)
                    .map_err(|_| "Enter tags as a JSON array of strings".to_owned())
            })
            .transpose()?;
        let deadline = self
            .changed(Field::Deadline)
            .map(|text| -> Result<_, String> {
                if text.is_empty() {
                    Ok(Clear {})
                } else if let Ok(value) = mcbtodo_client::parse_day(text) {
                    Ok(Set {
                        value: Deadline::Date { value },
                    })
                } else {
                    let moment = ZonedMoment::new(parse_time(text)?, timezone)
                        .map_err(|error| error.to_string())?;
                    Ok(Set {
                        value: Deadline::DateTime(moment),
                    })
                }
            })
            .transpose()?;
        let estimate = self
            .changed(Field::Estimate)
            .map(|text| {
                if text.is_empty() {
                    Ok(Clear {})
                } else {
                    text.parse::<NonZeroU32>()
                        .map(|value| Set { value })
                        .map_err(|_| "Estimate must be a positive whole number".to_owned())
                }
            })
            .transpose()?;
        let plan = if self.changed(Field::Start).is_some() || self.changed(Field::End).is_some() {
            let value = |field| {
                self.entries
                    .iter()
                    .find(|entry| entry.field == field)
                    .expect("both plan fields are shown together")
                    .value
                    .as_str()
            };
            let (start, end) = (value(Field::Start), value(Field::End));
            Some(if start.is_empty() && end.is_empty() {
                Clear {}
            } else {
                Set {
                    value: WorkItemPlan {
                        start: parse_time(start)?,
                        end: parse_time(end)?,
                    },
                }
            })
        } else {
            None
        };
        let patch = WorkItemPatch {
            title,
            priority,
            tags,
            deadline,
            estimate,
            plan,
        };
        if patch == WorkItemPatch::default() {
            return Err("No properties changed".into());
        }
        let inverse = WorkItemPatch {
            title: patch.title.as_ref().and(self.original.title.clone()),
            priority: patch.priority.and(self.original.priority),
            tags: patch.tags.as_ref().and(self.original.tags.clone()),
            deadline: patch.deadline.as_ref().and(self.original.deadline),
            estimate: patch.estimate.as_ref().and(self.original.estimate),
            plan: patch.plan.as_ref().and(self.original.plan),
        };
        Ok(Submission {
            id: self.id,
            revision: self.revision.clone(),
            patch,
            inverse,
        })
    }

    pub(super) fn handle(&mut self, key: KeyCode, timezone: chrono_tz::Tz) -> Action {
        match key {
            KeyCode::Tab => self.selected = (self.selected + 1) % self.entries.len(),
            KeyCode::BackTab => {
                self.selected = (self.selected + self.entries.len() - 1) % self.entries.len()
            }
            KeyCode::Delete => self.entries[self.selected].value.clear(),
            KeyCode::Backspace => {
                self.entries[self.selected].value.pop();
            }
            KeyCode::Char(ch) if !ch.is_control() => {
                let mut bytes = [0; 4];
                self.paste(ch.encode_utf8(&mut bytes));
            }
            KeyCode::Enter => match self.submission(timezone) {
                Ok(submission) => return Action::PatchWorkItem(submission),
                Err(error) => self.feedback = error,
            },
            _ => {}
        }
        Action::Continue
    }

    pub(super) fn paste(&mut self, text: &str) {
        let value = &mut self.entries[self.selected].value;
        if value.len().saturating_add(text.len()) > MAX_VALUE_BYTES
            || text.chars().any(char::is_control)
        {
            self.feedback = "Field requires bounded single-line input".into();
        } else {
            value.push_str(text);
        }
    }
}

fn original_field<T>(value: Option<T>) -> Option<WorkItemFieldEdit<T>> {
    Some(value.map_or(WorkItemFieldEdit::Clear {}, |value| {
        WorkItemFieldEdit::Set { value }
    }))
}

impl State {
    fn active_work_item_form(&mut self) -> Option<&mut Form> {
        match &mut self.overlay {
            Overlay::WorkItemEdit(form) => Some(form),
            Overlay::WorkQuery(panel) => panel.edit.as_mut(),
            _ => None,
        }
    }

    pub(super) fn patch_work_item(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        Submission {
            id,
            revision,
            patch,
            inverse,
        }: Submission,
    ) {
        let Some(form) = self
            .active_work_item_form()
            .filter(|form| form.id == id && form.revision == revision)
        else {
            return;
        };
        let title = form.title.clone();
        match Mutation::Patch(patch).write(root, vault, paths, id, &revision) {
            Ok((new_revision, synced)) => {
                if new_revision != revision {
                    self.undo_stack.push(UndoEntry {
                        id,
                        title,
                        revision: new_revision,
                        before_revision: revision,
                        summary: "property edit".into(),
                        inverse: Mutation::Patch(inverse),
                    });
                }
                if let Overlay::WorkQuery(panel) = &mut self.overlay {
                    panel.edit = None;
                } else {
                    self.overlay = Overlay::None;
                }
                self.finish_work_item_write(root, vault, Ok(synced), "properties saved");
            }
            Err(error) => {
                if matches!(error, WriteFailure::StaleRevision) {
                    self.reload(root, vault);
                }
                if let Some(form) = self.active_work_item_form() {
                    form.feedback = match error {
                        WriteFailure::StaleRevision => "Conflict · draft retained".into(),
                        error => format!("{error} · draft retained"),
                    };
                }
            }
        }
    }
}
