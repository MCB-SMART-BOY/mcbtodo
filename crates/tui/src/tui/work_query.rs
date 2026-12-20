//! Query panel and selection. The session owns at most one background read.

use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use chrono::{DateTime, Utc};
use crossterm::event::KeyCode;
use mcbtodo_client::markdown_local::work_query::{
    self, GroupKey, QueryContext, QueryResult, QueryRow, ValidatedQuery,
};
use mcbtodo_client::saved_views::{Catalog, Layout};
use mcbtodo_domain::{Id, WorkItemReadiness};
use mcbtodo_platform::WorkspacePaths;

use super::Workspace;

pub(super) const COMMAND_LIMIT: usize = work_query::MAX_QUERY_BYTES + 256;
const REFRESH_INTERVAL: Duration = Duration::from_secs(60);

pub(super) struct Request {
    source: Source,
    pub(super) as_of: Option<DateTime<Utc>>,
    query: Arc<ValidatedQuery>,
    saved: Option<Saved>,
}

pub(super) struct Saved {
    pub(super) id: String,
    pub(super) catalog: Catalog,
    label: String,
}

#[derive(Clone)]
enum Source {
    Preset(String),
    Json(Arc<str>),
    Search(Arc<str>),
}

impl Request {
    pub(super) fn all_default() -> Self {
        let json = r#"{"version":1,"filter":{"op":"all"},"sort":[{"by":"due","direction":"asc"},{"by":"priority","direction":"desc"}],"limit":50}"#;
        let query = work_query::parse(None, Some(json)).expect("static default query is valid");
        Self {
            source: Source::Json(Arc::from(json)),
            as_of: None,
            query: Arc::new(query),
            saved: None,
        }
    }

    pub(super) fn for_project(project_id: Id) -> Self {
        let json = format!(
            r#"{{"version":1,"filter":{{"op":"project","test":{{"op":"is","value":"{project_id}"}}}},"sort":[{{"by":"due","direction":"asc"}},{{"by":"priority","direction":"desc"}}],"limit":50}}"#
        );
        let query = work_query::parse(None, Some(&json)).expect("project query is valid");
        Self {
            source: Source::Json(Arc::from(json)),
            as_of: None,
            query: Arc::new(query),
            saved: None,
        }
    }

    pub(super) fn label(&self) -> &str {
        if let Some(saved) = &self.saved {
            return &saved.label;
        }
        match &self.source {
            Source::Preset(name) => name,
            Source::Json(_) => "all",
            Source::Search(_) => "search",
        }
    }

    pub(super) fn saved_id(&self) -> Option<&str> {
        self.saved.as_ref().map(|saved| saved.id.as_str())
    }

    pub(super) fn spawn(
        &self,
        loader: &mut Loader,
        vault: &Workspace,
        paths: &WorkspacePaths,
    ) -> Result<(), String> {
        let timezone = vault.timezone();
        let as_of = self.as_of.unwrap_or_else(Utc::now);
        let local = match vault {
            Workspace::Local(snapshot) => Some(Arc::clone(snapshot)),
            Workspace::Daemon { .. } => None,
        };
        let paths = paths.clone();
        let query = Arc::clone(&self.query);
        let source = self.source.clone();
        let (sender, receiver) = mpsc::channel();
        let run = move || {
            let reply = (|| -> Result<QueryResult> {
                if let Some(snapshot) = local {
                    let context = QueryContext::new(timezone, as_of)?;
                    work_query::query_work_items(&snapshot, &query, context)?.into_result()
                } else {
                    let (preset, json) = match &source {
                        Source::Preset(preset) => (Some(preset.as_str()), None),
                        Source::Json(json) | Source::Search(json) => (None, Some(json.as_ref())),
                    };
                    mcbtodo_client::daemon_client::query_work_items(
                        &paths, timezone, as_of, preset, json,
                    )
                }
            })();
            let _ = sender.send(reply.map_err(|error| format!("{error:#}")));
        };
        match thread::Builder::new()
            .name("work-item-query".into())
            .spawn(run)
        {
            Ok(_) => {
                loader.pending = Some((loader.generation, receiver));
                Ok(())
            }
            Err(error) => Err(format!("Cannot start WorkItem query: {error}")),
        }
    }
    pub(super) fn search(text: &str) -> Result<Self, String> {
        let query = ValidatedQuery::search(text).map_err(|error| error.to_string())?;
        let json = query.to_json().map_err(|error| error.to_string())?;
        Ok(Self {
            source: Source::Search(Arc::from(json)),
            as_of: None,
            query: Arc::new(query),
            saved: None,
        })
    }

    pub(super) fn preset(id: String, as_of: Option<DateTime<Utc>>) -> Result<Self> {
        let query = work_query::parse(Some(&id), None)?;
        Ok(Self {
            source: Source::Preset(id),
            as_of,
            query: Arc::new(query),
            saved: None,
        })
    }

    pub(super) fn parse(input: &str) -> Result<Self, String> {
        let usage = "Usage: work-query [at RFC3339] today|overdue|next|waiting|completed|json SPEC";
        let (first, remaining) = split(input);
        let (as_of, input) = if first == "at" {
            let (clock, query) = split(remaining);
            let instant = DateTime::parse_from_rfc3339(clock)
                .map_err(|_| "Use an RFC 3339 as-of instant with an explicit offset")?;
            (Some(instant.to_utc()), query)
        } else {
            (None, input)
        };
        let (head, tail) = split(input);
        let (source, query) = if head == "json" {
            let query = work_query::parse(None, Some(tail)).map_err(|error| error.to_string())?;
            (Source::Json(Arc::from(tail)), query)
        } else if !head.is_empty() && tail.trim().is_empty() {
            let query = work_query::parse(Some(head), None).map_err(|error| error.to_string())?;
            (Source::Preset(head.to_owned()), query)
        } else {
            return Err(usage.into());
        };
        Ok(Self {
            source,
            as_of,
            query: Arc::new(query),
            saved: None,
        })
    }

    pub(super) fn from_saved(
        catalog: Catalog,
        id: String,
        as_of: Option<DateTime<Utc>>,
    ) -> Result<Self> {
        let definition = catalog.get(&id)?;
        let Layout::List = definition.layout();
        Ok(Self {
            source: Source::Json(Arc::from(definition.query_json())),
            as_of,
            query: Arc::clone(definition.query()),
            saved: Some(Saved {
                label: format!("{} [{id}]", definition.name()),
                id,
                catalog,
            }),
        })
    }
}

pub(super) fn split(input: &str) -> (&str, &str) {
    let input = input.trim_start();
    input.split_once(char::is_whitespace).unwrap_or((input, ""))
}

pub(super) type Reply = Result<QueryResult, String>;

#[derive(Default)]
pub(super) struct Loader {
    pending: Option<(u64, Receiver<Reply>)>,
    generation: u64,
}

impl Loader {
    pub(super) fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn try_recv(&mut self) -> Option<Option<Reply>> {
        let (generation, receiver) = self.pending.as_ref()?;
        let result = match receiver.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("WorkItem query worker stopped".into()),
        };
        let current = *generation == self.generation;
        self.pending = None;
        Some(current.then_some(result))
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

pub(super) const AUTO_REFRESH_INTERVAL: Duration = REFRESH_INTERVAL;

pub(super) struct Panel {
    request: Request,
    pub(super) page: Option<Reply>,
    selected: Option<Id>,
    requested_at: Option<Instant>,
    timezone: Option<chrono_tz::Tz>,
    pub(super) edit: Option<super::work_item_edit::Form>,
    pub(super) batch: Option<Box<super::work_item_batch::Review>>,
    marks: Vec<mcbtodo_client::markdown_local::work_item_batch::MarkedTarget>,
}

impl Panel {
    pub(super) fn new(request: Request) -> Self {
        Self {
            request,
            page: None,
            selected: None,
            requested_at: None,
            timezone: None,
            edit: None,
            batch: None,
            marks: Vec::new(),
        }
    }

    pub(super) fn label(&self) -> &str {
        if let Some(saved) = &self.request.saved {
            return &saved.label;
        }
        match &self.request.source {
            Source::Preset(name) => name,
            Source::Json(_) => "custom",
            Source::Search(_) => "search",
        }
    }

    pub(super) fn saved(&self) -> Option<&Saved> {
        self.request.saved.as_ref()
    }

    pub(super) fn query_json(&self) -> Result<Arc<str>> {
        match &self.request.source {
            Source::Json(json) | Source::Search(json) => Ok(Arc::clone(json)),
            Source::Preset(_) => Ok(Arc::from(self.request.query.to_json()?)),
        }
    }

    pub(super) fn invalidate(&mut self, loader: &mut Loader) {
        loader.generation = loader.generation.wrapping_add(1);
        self.requested_at = None;
        self.page = None;
    }

    pub(super) fn preserve_marks_from(&mut self, previous: &mut Self) {
        self.marks = std::mem::take(&mut previous.marks);
    }

    pub(super) fn clear_marks(&mut self) -> String {
        if self.marks.is_empty() {
            return "No marked WorkItems".into();
        }
        let count = self.marks.len();
        self.marks.clear();
        format!("Cleared {count} marked WorkItems")
    }

    pub(super) fn clear_marks_quiet(&mut self) {
        self.marks.clear();
    }

    pub(super) fn marked_count(&self) -> usize {
        self.marks.len()
    }

    pub(super) fn hidden_marks_count(&self) -> usize {
        let Some(Ok(page)) = &self.page else {
            return self.marks.len();
        };
        self.marks
            .iter()
            .filter(|mark| {
                !page
                    .groups
                    .iter()
                    .flat_map(|group| &group.rows)
                    .any(|row| row.id == mark.id())
            })
            .count()
    }

    pub(super) fn toggle_mark(&mut self) -> String {
        let Some(id) = self.selected_row().map(|row| row.id) else {
            return "Select a confirmed query row".into();
        };
        if let Some(index) = self.marks.iter().position(|mark| mark.id() == id) {
            self.marks.remove(index);
        } else {
            if self.marks.len() == mcbtodo_client::markdown_local::work_item_batch::MAX_TARGETS {
                return "At most 16 WorkItems can be marked".into();
            }
            let Some(Ok(page)) = &self.page else {
                return "Select a confirmed query row".into();
            };
            match mcbtodo_client::markdown_local::work_item_batch::MarkedTarget::from_page(page, id)
            {
                Ok(mark) => self.marks.push(mark),
                Err(error) => return error.to_string(),
            }
        }
        let total = self.marks.len();
        let hidden = self.hidden_marks_count();
        if total == 0 {
            "0 marked".into()
        } else if hidden > 0 {
            format!("{total} marked ({hidden} hidden) · :work-batch · c clear")
        } else {
            format!("{total} marked · :work-batch · c clear")
        }
    }

    pub(super) fn batch_selection(
        &self,
        change: mcbtodo_domain::WorkItemBatchChange,
    ) -> Result<mcbtodo_client::markdown_local::work_item_batch::Selection> {
        if self.marks.is_empty() {
            anyhow::bail!("Mark 1–16 WorkItems in a query first");
        }
        mcbtodo_client::markdown_local::work_item_batch::Selection::from_marked(&self.marks, change)
    }

    pub(super) fn poll(
        &mut self,
        loader: &mut Loader,
        vault: &Workspace,
        paths: &WorkspacePaths,
    ) -> bool {
        let timezone = vault.timezone();
        let now = Instant::now();
        if self.timezone != Some(timezone)
            || self.request.as_of.is_none()
                && self
                    .requested_at
                    .is_some_and(|started| now.duration_since(started) >= REFRESH_INTERVAL)
        {
            self.invalidate(loader);
            self.timezone = Some(timezone);
        }
        if let Some((generation, receiver)) = &loader.pending {
            let result = match receiver.try_recv() {
                Ok(reply) => reply,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Err("WorkItem query worker stopped".into()),
            };
            let current = *generation == loader.generation;
            loader.pending = None;
            if current {
                self.install(result);
                return true;
            }
        }
        if self.requested_at.is_some() {
            return false;
        }
        self.requested_at = Some(now);
        if let Err(error) = self.request.spawn(loader, vault, paths) {
            self.install(Err(error));
        }
        true
    }

    fn install(&mut self, result: Reply) {
        if let Ok(page) = &result {
            let mut ids = page
                .groups
                .iter()
                .flat_map(|group| group.rows.iter().map(|row| row.id));
            let first = ids.next();
            if self.selected != first && !ids.any(|id| Some(id) == self.selected) {
                self.selected = first;
            }
        }
        self.page = Some(result);
    }

    pub(super) fn navigate(&mut self, key: KeyCode) {
        let Some(Ok(page)) = &self.page else { return };
        let ids: Vec<_> = page
            .groups
            .iter()
            .flat_map(|group| group.rows.iter().map(|row| row.id))
            .collect();
        let row = ids
            .iter()
            .position(|id| Some(*id) == self.selected)
            .unwrap_or_default();
        self.selected = ids.get(navigate_row(key, row, ids.len())).copied();
    }

    pub(super) fn selected_row(&self) -> Option<&QueryRow> {
        let result = self.page.as_ref()?.as_ref().ok()?;
        let id = self.selected?;
        result
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .find(|row| row.id == id)
    }

    pub(super) fn display(&self) -> Display {
        let result = match &self.page {
            None => return Display::Message("Loading WorkItems…".into()),
            Some(Err(error)) => return Display::Message(format!("Query failed · {error}")),
            Some(Ok(result)) if result.groups.is_empty() => {
                return Display::Message("No matching WorkItems".into());
            }
            Some(Ok(result)) => result,
        };
        let mut rows = Vec::new();
        let mut selected = 0;
        for group in &result.groups {
            if let Some(key) = group.key {
                let title = match key {
                    GroupKey::Project { value: Some(id) } => format!("Project {id}"),
                    GroupKey::Project { value: None } => "Unassigned".into(),
                    GroupKey::Status { value } => format!("Status {value:?}"),
                    GroupKey::Priority { value } => format!("Priority {value:?}"),
                };
                rows.push((true, title));
            }
            for row in &group.rows {
                if Some(row.id) == self.selected {
                    selected = rows.len();
                }
                let reason = match &row.readiness {
                    WorkItemReadiness::Blocked { prerequisite_ids } => {
                        format!(" · blocked ({})", prerequisite_ids.len())
                    }
                    _ => String::new(),
                };
                rows.push((
                    false,
                    format!(
                        "{}{} · {:?}{reason} · {}",
                        if self.marks.iter().any(|mark| mark.id() == row.id) {
                            "[x] "
                        } else {
                            ""
                        },
                        row.title,
                        row.status,
                        row.id
                    ),
                ));
            }
        }
        if result.has_more {
            rows.push((true, "More matches · Narrow the query".into()));
        }
        Display::Rows { rows, selected }
    }
}

pub(super) fn navigate_row(key: KeyCode, row: usize, count: usize) -> usize {
    let last = count.saturating_sub(1);
    match key {
        KeyCode::Up | KeyCode::Char('k') => row.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => row.saturating_add(1).min(last),
        KeyCode::PageUp => row.saturating_sub(10),
        KeyCode::PageDown => row.saturating_add(10).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => row,
    }
}

pub(super) enum Display {
    Message(String),
    Rows {
        rows: Vec<(bool, String)>,
        selected: usize,
    },
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    const CLOCK: &str = "2026-11-24T15:30:00Z";
    const ZONE: chrono_tz::Tz = chrono_tz::Asia::Shanghai;

    fn workspace() -> Workspace {
        Workspace::load(
            Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tests/fixtures/workitem-query/vault"
            )),
            ZONE,
        )
        .unwrap()
    }

    #[test]
    fn invalidation_discards_old_reply_and_refresh_keeps_uuid_focus() {
        let vault = workspace();
        let paths = WorkspacePaths::from_home(tempfile::tempdir().unwrap().path().to_owned());
        let mut loader = Loader::default();
        let mut panel = Panel::new(Request::parse(&format!("at {CLOCK} today")).unwrap());
        panel.timezone = Some(ZONE);
        let Workspace::Local(snapshot) = &vault else {
            unreachable!();
        };
        let result = work_query::query_work_items(
            snapshot,
            &panel.request.query,
            QueryContext::new(ZONE, CLOCK.parse().unwrap()).unwrap(),
        )
        .unwrap()
        .into_result()
        .unwrap();
        panel.install(Ok(result));
        panel.navigate(KeyCode::Down);
        let selected = panel.selected;
        assert_eq!(
            selected.unwrap().to_string(),
            "46000000-0000-4000-8000-000000000001"
        );

        let (sender, receiver) = mpsc::channel();
        loader.pending = Some((loader.generation, receiver));
        panel.invalidate(&mut loader);
        assert!(!panel.poll(&mut loader, &vault, &paths));
        sender.send(Err("stale response".into())).unwrap();
        assert!(panel.poll(&mut loader, &vault, &paths));
        assert!(panel.page.is_none());
        let (generation, receiver) = loader.pending.take().unwrap();
        assert_eq!(generation, loader.generation);
        let mut result = receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        result.groups[0].rows.reverse();
        panel.install(Ok(result));
        assert_eq!(panel.selected, selected);
    }

    #[test]
    fn elapsed_interval_refreshes_live_queries_but_keeps_frozen_queries() {
        let vault = workspace();
        let paths = WorkspacePaths::from_home(tempfile::tempdir().unwrap().path().to_owned());
        for (input, live) in [
            (String::from("today"), true),
            (format!("at {CLOCK} today"), false),
        ] {
            let mut panel = Panel::new(Request::parse(&input).unwrap());
            let mut loader = Loader::default();
            panel.timezone = Some(ZONE);
            panel.requested_at = Some(Instant::now() - REFRESH_INTERVAL);
            assert_eq!(panel.poll(&mut loader, &vault, &paths), live);
            if let Some((_, receiver)) = loader.pending {
                let result = receiver
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap()
                    .unwrap();
                assert_eq!(result.timezone, ZONE);
                assert_ne!(result.as_of, CLOCK.parse::<DateTime<Utc>>().unwrap());
            } else {
                assert!(!live);
            }
        }
    }
}
