//! Command prompt and chooser for the shared Saved Views catalog.

use anyhow::{Result, anyhow, ensure};
use chrono::{DateTime, Utc};
use crossterm::event::KeyCode;
use mcbtodo_client::markdown_local::work_query::Preset;
use mcbtodo_client::saved_views::{self, Catalog};
use mcbtodo_platform::{ConfigConflict, WorkspacePaths};

use super::{Overlay, State, work_query};
use work_query::{Display, Panel, Request, navigate_row, split};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Command {
    List,
    Open {
        id: String,
        as_of: Option<DateTime<Utc>>,
    },
    Create {
        id: String,
        name: String,
        query: String,
    },
    Save {
        id: String,
        name: String,
    },
    Update {
        name: Option<String>,
        query: Option<String>,
    },
    Remove,
}

impl Command {
    pub(super) fn parse(input: &str) -> Result<Self, String> {
        let (operation, arguments) = split(input);
        let arguments = arguments.trim();
        match operation {
            "" | "list" if arguments.is_empty() => Ok(Self::List),
            "open" => {
                let (id, clock) = split(arguments);
                let as_of = if clock.trim().is_empty() {
                    None
                } else {
                    Some(
                        DateTime::parse_from_rfc3339(clock.trim())
                            .map_err(|_| "Use an RFC 3339 as-of instant with an explicit offset")?
                            .to_utc(),
                    )
                };
                Ok(Self::Open { id: id.into(), as_of })
            }
            "create" => {
                let (id, rest) = split(arguments);
                let (name, query) = rest.split_once('|').ok_or("Usage: saved-view create ID NAME | JSON")?;
                Ok(Self::Create { id: id.into(), name: name.trim().into(), query: query.trim().into() })
            }
            "save" => {
                let (id, name) = split(arguments);
                Ok(Self::Save { id: id.into(), name: name.trim().into() })
            }
            "update" if !arguments.is_empty() => {
                let (name, query) = arguments
                    .split_once('|')
                    .map_or((arguments, None), |(name, query)| (name.trim(), Some(query.trim().into())));
                Ok(Self::Update { name: (!name.is_empty()).then(|| name.into()), query })
            }
            "remove" if arguments.is_empty() => Ok(Self::Remove),
            _ => Err("Usage: saved-view [list|open ID [RFC3339]|create ID NAME | JSON|save ID NAME|update NAME [| JSON]|remove]".into()),
        }
    }
}

pub(super) struct Picker {
    entries: Vec<(String, String)>,
    selected: usize,
}

impl Picker {
    fn new(catalog: Option<&Catalog>, previous_id: Option<&str>) -> Self {
        let mut entries: Vec<_> = Preset::NAMES
            .iter()
            .map(|id| (id.to_string(), format!("{id} · built-in")))
            .collect();
        if let Some(catalog) = catalog {
            entries.extend(
                catalog
                    .definitions()
                    .map(|(id, definition)| (id.into(), format!("{id} · {}", definition.name()))),
            );
        }
        let selected = entries
            .iter()
            .position(|(id, _)| Some(id.as_str()) == previous_id)
            .unwrap_or(0);
        Self { entries, selected }
    }

    fn selected_id(&self) -> &str {
        &self.entries[self.selected].0
    }

    pub(super) fn open_selected(&self) -> Command {
        Command::Open {
            id: self.selected_id().into(),
            as_of: None,
        }
    }

    pub(super) fn navigate(&mut self, key: KeyCode) {
        self.selected = navigate_row(key, self.selected, self.entries.len());
    }

    pub(super) fn display(&self) -> Display {
        Display::Rows {
            rows: self
                .entries
                .iter()
                .map(|(_, label)| (false, label.clone()))
                .collect(),
            selected: self.selected,
        }
    }
}

impl State {
    pub(super) fn apply_saved_view(&mut self, paths: &WorkspacePaths, command: Command) {
        if let Err(error) = self.run_saved_view(paths, command) {
            self.message = if error.is::<ConfigConflict>() {
                "Config changed on disk · Reopen the saved view and retry".into()
            } else {
                format!("{error:#}").replace(['\n', '\r'], " ")
            };
        }
    }

    fn run_saved_view(&mut self, paths: &WorkspacePaths, command: Command) -> Result<()> {
        match command {
            Command::List => return self.list_saved_views(paths),
            Command::Open { id, as_of } => {
                self.open_work_query(open(paths, id, as_of)?);
            }
            Command::Create { id, name, query } => {
                Catalog::read(paths)?.create(paths, &id, &name, &query)?;
                self.show_published_view(paths, id, "Saved");
            }
            Command::Save { id, name } => {
                let query = self.query_panel()?.query_json()?;
                Catalog::read(paths)?.create(paths, &id, &name, &query)?;
                self.show_published_view(paths, id, "Saved");
            }
            Command::Update { name, query } => {
                ensure!(
                    name.is_some() || query.is_some(),
                    "Provide a name or query JSON"
                );
                let saved = self.query_panel()?.saved().ok_or_else(custom_required)?;
                let id = saved.id.clone();
                saved
                    .catalog
                    .update(paths, &id, name.as_deref(), query.as_deref())?;
                self.show_published_view(paths, id, "Updated");
            }
            Command::Remove => {
                let saved = self.query_panel()?.saved().ok_or_else(custom_required)?;
                let id = saved.id.clone();
                saved.catalog.remove(paths, &id)?;
                match self.list_saved_views(paths) {
                    Ok(()) => self.message = format!("Removed saved view {id}"),
                    Err(error) => {
                        self.message = format!("Removed saved view {id} · {error:#}")
                            .replace(['\n', '\r'], " ")
                    }
                }
            }
        }
        Ok(())
    }

    fn query_panel(&self) -> Result<&Panel> {
        if let Overlay::WorkQuery(panel) = &self.overlay {
            Ok(panel)
        } else {
            Err(anyhow!("Open a WorkItem query first"))
        }
    }

    fn list_saved_views(&mut self, paths: &WorkspacePaths) -> Result<()> {
        let previous_id = match &self.overlay {
            Overlay::SavedViews(picker) => Some(picker.selected_id()),
            Overlay::WorkQuery(panel) => panel.saved().map(|saved| saved.id.as_str()),
            _ => None,
        };
        let catalog = Catalog::read(paths);
        self.overlay = Overlay::SavedViews(Picker::new(catalog.as_ref().ok(), previous_id));
        self.message.clear();
        catalog.map(|_| ())
    }

    fn show_published_view(&mut self, paths: &WorkspacePaths, id: String, verb: &str) {
        let feedback = format!("{verb} view {id}");
        self.message = match open(paths, id, None) {
            Ok(request) => {
                self.open_work_query(request);
                feedback
            }
            Err(error) => {
                format!("{feedback} · Reopen failed · {error:#}").replace(['\n', '\r'], " ")
            }
        };
    }
}

fn open(paths: &WorkspacePaths, id: String, as_of: Option<DateTime<Utc>>) -> Result<Request> {
    saved_views::check_id(&id)?;
    if Preset::NAMES.contains(&id.as_str()) {
        return Request::preset(id, as_of);
    }
    Request::from_saved(Catalog::read(paths)?, id, as_of)
}

fn custom_required() -> anyhow::Error {
    anyhow!("Open a custom saved view first · Built-in views are read-only")
}
