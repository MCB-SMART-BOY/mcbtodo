//! Multi-pane Task & Project Workspace (`View::Tasks`).
//!
//! Backed strictly by the shared V1 WorkItem query / Saved Views contract
//! (`mcbtodo_client::markdown_local::work_query` and `mcbtodo_client::saved_views`) plus
//! non-blocking Project metadata from `Workspace::cached_outline`.
//!
//! Each pane (List, Tree, Board, Inspector) retains its own stable UUID
//! selection and scroll position across pane switches, close/reopen, and
//! terminal resizes. No query filtering or lifecycle rules are re-implemented
//! in the UI.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    time::Instant,
};

use anyhow::Result;
use chrono::DateTime;
use crossterm::event::KeyCode;
use mcbtodo_client::markdown_local::{
    OutlineItem,
    work_query::{GroupKey, Preset, QueryResult, QueryRow},
};
use mcbtodo_client::saved_views::{self, Catalog};
use mcbtodo_domain::{
    Id, Priority, WorkItemPlacement, WorkItemReadiness, WorkItemSource, WorkItemStatus,
    time::Deadline,
};
use mcbtodo_platform::WorkspacePaths;

use super::{
    Action, Overlay, State, Workspace,
    creation::WorkItemDestination,
    keymap::{KeyScope, Keymap},
    registry::{CommandId, Mode, WorkFocus},
    review::{ReviewViewport, append_review_line},
    work_query::{self, AUTO_REFRESH_INTERVAL, Loader, Reply, Request, navigate_row},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Pane {
    List,
    Tree,
    Board,
    Inspector,
}

impl Pane {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::List => "List",
            Self::Tree => "Tree",
            Self::Board => "Board",
            Self::Inspector => "Inspector",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum BoardColumn {
    Todo,
    InProgress,
    WaitingReview,
    Completed,
    Cancelled,
    Archived,
}

impl BoardColumn {
    pub(super) const PRIMARY: [Self; 4] = [
        Self::Todo,
        Self::InProgress,
        Self::WaitingReview,
        Self::Completed,
    ];

    pub(super) const fn from_status(status: WorkItemStatus) -> Self {
        match status {
            WorkItemStatus::Todo => Self::Todo,
            WorkItemStatus::InProgress => Self::InProgress,
            WorkItemStatus::WaitingReview => Self::WaitingReview,
            WorkItemStatus::Completed => Self::Completed,
            WorkItemStatus::Cancelled => Self::Cancelled,
            WorkItemStatus::Archived => Self::Archived,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Todo => "Todo",
            Self::InProgress => "In progress",
            Self::WaitingReview => "Review",
            Self::Completed => "Done",
            Self::Cancelled => "Cancelled",
            Self::Archived => "Archived",
        }
    }
}

pub(super) const fn next_status(status: WorkItemStatus) -> Option<WorkItemStatus> {
    match status {
        WorkItemStatus::Todo => Some(WorkItemStatus::InProgress),
        WorkItemStatus::InProgress => Some(WorkItemStatus::WaitingReview),
        WorkItemStatus::WaitingReview => Some(WorkItemStatus::Completed),
        WorkItemStatus::Cancelled => Some(WorkItemStatus::Todo),
        WorkItemStatus::Completed | WorkItemStatus::Archived => None,
    }
}

pub(super) const fn prev_status(status: WorkItemStatus) -> Option<WorkItemStatus> {
    match status {
        WorkItemStatus::InProgress => Some(WorkItemStatus::Todo),
        WorkItemStatus::WaitingReview => Some(WorkItemStatus::InProgress),
        WorkItemStatus::Completed => Some(WorkItemStatus::Todo),
        WorkItemStatus::Todo | WorkItemStatus::Cancelled | WorkItemStatus::Archived => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TreeTarget {
    Project(Id),
    Independent,
    WorkItem(Id),
}

#[derive(Clone, Debug)]
pub(super) struct ProjectMeta {
    pub(super) id: Id,
    pub(super) title: String,
    pub(super) revision: String,
}

#[derive(Clone, Debug)]
pub(super) struct ListItemRow {
    pub(super) heading: bool,
    pub(super) label: String,
}

#[derive(Clone, Debug)]
pub(super) struct TreeItemRow {
    pub(super) target: TreeTarget,
    pub(super) label: String,
    pub(super) is_project: bool,
    pub(super) blocked: bool,
}

#[derive(Clone, Debug)]
pub(super) struct BoardCard {
    pub(super) id: Id,
    pub(super) label: String,
    pub(super) blocked: bool,
}

#[derive(Clone, Debug)]
pub(super) struct BoardColumnView {
    pub(super) column: BoardColumn,
    pub(super) cards: Vec<BoardCard>,
    pub(super) selected: usize,
    pub(super) scroll: RowScroll,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RowScroll {
    selected: Option<usize>,
    offset: usize,
}

impl RowScroll {
    pub(super) fn visible_offset(&mut self, selected: usize, height: usize) -> usize {
        let offset = self
            .offset
            .clamp((selected + 1).saturating_sub(height), selected);
        if self.selected != Some(selected) {
            self.selected = Some(selected);
            self.offset = offset;
        }
        offset
    }
}

pub(super) enum QueryState {
    Loading,
    Error(String),
    Ready,
}

pub(super) struct WorkspaceProjection<'a> {
    pub(super) active_pane: Pane,
    pub(super) primary_pane: Pane,
    pub(super) inspector_open: bool,
    pub(super) query_label: String,
    pub(super) project_scope_title: Option<String>,
    pub(super) query_state: QueryState,
    pub(super) total_items: usize,
    pub(super) has_more: bool,
    pub(super) list_rows: Vec<ListItemRow>,
    pub(super) list_selected: usize,
    pub(super) list_scroll: &'a Cell<RowScroll>,
    pub(super) tree_rows: Vec<TreeItemRow>,
    pub(super) tree_selected: usize,
    pub(super) tree_scroll: &'a Cell<RowScroll>,
    pub(super) board_columns: Vec<BoardColumnView>,
    pub(super) board_active_column: usize,
    pub(super) board_scrolls: &'a RefCell<BTreeMap<BoardColumn, RowScroll>>,
    pub(super) inspector_title: String,
    pub(super) inspector_text: String,
    pub(super) inspector_viewport: &'a ReviewViewport,
    pub(super) hint: String,
    pub(super) compact_hints: [String; 3],
    pub(super) pane_keys: [String; 4],
}

pub(super) struct SavedViewChooser {
    entries: Vec<(Option<String>, String)>,
    selected: usize,
}

impl SavedViewChooser {
    pub(super) fn new(catalog: Option<&Catalog>, current_id: Option<&str>) -> Self {
        let mut entries = vec![(None, "all · All WorkItems (default)".to_owned())];
        entries.extend(
            Preset::NAMES
                .iter()
                .map(|id| (Some((*id).to_owned()), format!("{id} · built-in"))),
        );
        if let Some(catalog) = catalog {
            entries.extend(catalog.definitions().map(|(id, definition)| {
                (Some(id.to_owned()), format!("{id} · {}", definition.name()))
            }));
        }
        let selected = entries
            .iter()
            .position(|(id, _)| id.as_deref() == current_id)
            .unwrap_or(0);
        Self { entries, selected }
    }

    pub(super) fn navigate(&mut self, key: KeyCode) {
        self.selected = navigate_row(key, self.selected, self.entries.len());
    }

    pub(super) fn selected_id(&self) -> Option<&str> {
        self.entries
            .get(self.selected)
            .and_then(|(id, _)| id.as_deref())
    }

    pub(super) fn display(&self) -> work_query::Display {
        work_query::Display::Rows {
            rows: self
                .entries
                .iter()
                .map(|(_, label)| (false, label.clone()))
                .collect(),
            selected: self.selected,
        }
    }
}

pub(super) struct WorkspaceState {
    pub(super) active_pane: Pane,
    pub(super) inspector_open: bool,
    pub(super) inspector_return_pane: Pane,
    request: Request,
    saved_before_scope: Option<Request>,
    project_scope: Option<(Id, String)>,
    loader: Loader,
    pub(super) page: Option<Reply>,
    requested_at: Option<Instant>,
    timezone: Option<chrono_tz::Tz>,
    pub(super) list_selected: Option<Id>,
    list_scroll: Cell<RowScroll>,
    pub(super) tree_selected: Option<TreeTarget>,
    tree_collapsed: BTreeSet<Id>,
    tree_scroll: Cell<RowScroll>,
    pub(super) board_column: BoardColumn,
    pub(super) board_selected: Option<Id>,
    board_selected_by_col: BTreeMap<BoardColumn, Id>,
    board_scroll_by_col: RefCell<BTreeMap<BoardColumn, RowScroll>>,
    pub(super) inspector_viewport: ReviewViewport,
    inspector_target: Option<Id>,
    captured: Option<(Id, Pane)>,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self {
            active_pane: Pane::List,
            inspector_open: false,
            inspector_return_pane: Pane::List,
            request: Request::all_default(),
            saved_before_scope: None,
            project_scope: None,
            loader: Loader::default(),
            page: None,
            requested_at: None,
            timezone: None,
            list_selected: None,
            list_scroll: Cell::default(),
            tree_selected: None,
            tree_collapsed: BTreeSet::new(),
            tree_scroll: Cell::default(),
            board_column: BoardColumn::Todo,
            board_selected: None,
            board_selected_by_col: BTreeMap::new(),
            board_scroll_by_col: RefCell::new(BTreeMap::new()),
            inspector_viewport: ReviewViewport::default(),
            inspector_target: None,
            captured: None,
        }
    }
}

impl WorkspaceState {
    pub(super) fn has_pending_query(&self) -> bool {
        self.loader.is_pending()
    }

    pub(super) fn projects() -> Self {
        Self {
            active_pane: Pane::Tree,
            inspector_return_pane: Pane::Tree,
            ..Self::default()
        }
    }

    pub(super) fn query_label(&self) -> String {
        if let Some((_, title)) = &self.project_scope {
            format!("Project: {title}")
        } else {
            self.request.label().to_owned()
        }
    }

    pub(super) fn current_saved_id(&self) -> Option<&str> {
        self.request.saved_id()
    }

    pub(super) fn invalidate(&mut self) {
        self.refresh();
        self.page = None;
    }

    pub(super) fn refresh(&mut self) {
        self.loader.bump();
        self.requested_at = None;
    }

    pub(super) fn set_request(&mut self, request: Request) {
        self.project_scope = None;
        self.saved_before_scope = None;
        self.request = request;
        self.invalidate();
    }

    pub(super) fn open_saved_view(
        &mut self,
        paths: &WorkspacePaths,
        id: Option<&str>,
    ) -> Result<String> {
        match id {
            None => {
                self.set_request(Request::all_default());
                Ok("Workspace view · all".into())
            }
            Some(id) => {
                saved_views::check_id(id)?;
                let request = if Preset::NAMES.contains(&id) {
                    Request::preset(id.to_owned(), None)?
                } else {
                    Request::from_saved(Catalog::read(paths)?, id.to_owned(), None)?
                };
                let label = request.label().to_owned();
                self.set_request(request);
                Ok(format!("Workspace view · {label}"))
            }
        }
    }

    pub(super) fn toggle_project_scope(&mut self, project_id: Id, title: String) -> String {
        if self
            .project_scope
            .as_ref()
            .is_some_and(|(id, _)| *id == project_id)
        {
            self.clear_project_scope();
            return "Project filter cleared".into();
        }
        let next = Request::for_project(project_id);
        let previous = std::mem::replace(&mut self.request, next);
        if self.saved_before_scope.is_none() {
            self.saved_before_scope = Some(previous);
        }
        self.project_scope = Some((project_id, title.clone()));
        self.invalidate();
        format!("Scoped to Project · {title}")
    }

    pub(super) fn clear_project_scope(&mut self) -> bool {
        if self.project_scope.take().is_none() {
            return false;
        }
        self.request = self
            .saved_before_scope
            .take()
            .unwrap_or_else(Request::all_default);
        self.invalidate();
        true
    }

    pub(super) fn poll(
        &mut self,
        vault: &Workspace,
        paths: &WorkspacePaths,
        outline: Option<&[OutlineItem]>,
    ) -> bool {
        let timezone = vault.timezone();
        let now = Instant::now();
        if self.timezone != Some(timezone) {
            self.invalidate();
            self.timezone = Some(timezone);
        } else if self.request.as_of.is_none()
            && self
                .requested_at
                .is_some_and(|started| now.duration_since(started) >= AUTO_REFRESH_INTERVAL)
        {
            self.refresh();
        }
        if let Some(maybe_reply) = self.loader.try_recv() {
            if let Some(reply) = maybe_reply {
                self.install(reply, outline);
                return true;
            }
        } else if self.loader.is_pending() {
            return false;
        }
        if self.requested_at.is_some() {
            return false;
        }
        self.requested_at = Some(now);
        if let Err(error) = self.request.spawn(&mut self.loader, vault, paths) {
            self.install(Err(error), outline);
        }
        true
    }

    pub(super) fn install(&mut self, result: Reply, outline: Option<&[OutlineItem]>) {
        if let Ok(page) = &result {
            if let Some((id, pane)) = self.captured.take()
                && let Some(row) = page_rows(page).find(|row| row.id == id)
            {
                match pane {
                    Pane::List => self.list_selected = Some(id),
                    Pane::Board => self.focus_board_card(id, row.status),
                    Pane::Tree => {
                        self.tree_selected = Some(TreeTarget::WorkItem(id));
                        if let Some(project_id) = row.project_id {
                            self.tree_collapsed.remove(&project_id);
                        }
                        let mut parent = row.parent_id;
                        let mut visited = BTreeSet::new();
                        while let Some(id) = parent.filter(|id| visited.insert(*id)) {
                            self.tree_collapsed.remove(&id);
                            parent = page_rows(page)
                                .find(|row| row.id == id)
                                .and_then(|row| row.parent_id);
                        }
                    }
                    Pane::Inspector => unreachable!("a primary capture pane"),
                }
            }
            let all_ids: Vec<Id> = page_rows(page).map(|row| row.id).collect();
            if !self
                .list_selected
                .is_some_and(|selected| all_ids.contains(&selected))
            {
                self.list_selected = all_ids.first().copied();
            }

            let columns = self.visible_columns_for(page);
            if !columns.contains(&self.board_column) {
                self.board_column = columns.first().copied().unwrap_or(BoardColumn::Todo);
            }
            for column in &columns {
                let col_ids: Vec<Id> = page_rows(page)
                    .filter(|row| BoardColumn::from_status(row.status) == *column)
                    .map(|row| row.id)
                    .collect();
                let keep = self
                    .board_selected_by_col
                    .get(column)
                    .copied()
                    .filter(|id| col_ids.contains(id));
                match keep.or_else(|| col_ids.first().copied()) {
                    Some(id) => {
                        self.board_selected_by_col.insert(*column, id);
                    }
                    None => {
                        self.board_selected_by_col.remove(column);
                    }
                }
            }
            let active_col_ids: Vec<Id> = page_rows(page)
                .filter(|row| BoardColumn::from_status(row.status) == self.board_column)
                .map(|row| row.id)
                .collect();
            if !self
                .board_selected
                .is_some_and(|id| active_col_ids.contains(&id))
            {
                self.board_selected = self
                    .board_selected_by_col
                    .get(&self.board_column)
                    .copied()
                    .or_else(|| active_col_ids.first().copied());
            }

            let tree = build_tree_rows(page, outline, &self.tree_collapsed);
            // Keep an existing Tree focus while Outline is loading. With no
            // focus yet, let the complete Tree choose its first row.
            if outline.is_some()
                && !self
                    .tree_selected
                    .is_some_and(|target| tree.iter().any(|row| row.target == target))
            {
                self.tree_selected = tree.first().map(|row| row.target);
            }
        }
        self.page = Some(result);
        self.reconcile_inspector();
    }

    pub(super) fn select_capture(&mut self, id: Id) {
        self.captured = Some((id, self.effective_primary_pane()));
    }

    fn reconcile_tree(&mut self, outline: &[OutlineItem]) {
        if let Some(Ok(page)) = &self.page {
            let rows = build_tree_rows(page, Some(outline), &self.tree_collapsed);
            if !rows
                .iter()
                .any(|row| Some(row.target) == self.tree_selected)
            {
                self.tree_selected = rows.first().map(|row| row.target);
            }
        }
    }

    pub(super) fn set_pane(&mut self, pane: Pane) {
        match pane {
            Pane::Inspector => self.open_or_focus_inspector(),
            primary => {
                self.active_pane = primary;
                self.inspector_return_pane = primary;
            }
        }
    }

    pub(super) fn cycle_pane(&mut self, forward: bool) {
        let mut order = vec![Pane::List, Pane::Tree, Pane::Board];
        if self.inspector_open {
            order.push(Pane::Inspector);
        }
        let current = order
            .iter()
            .position(|&pane| pane == self.active_pane)
            .unwrap_or(0);
        let next = if forward {
            (current + 1) % order.len()
        } else {
            (current + order.len() - 1) % order.len()
        };
        let target = order[next];
        if target != Pane::Inspector {
            self.inspector_return_pane = target;
        }
        self.active_pane = target;
    }

    pub(super) fn open_or_focus_inspector(&mut self) {
        if self.active_pane == Pane::Inspector {
            self.close_inspector();
            return;
        }
        self.inspector_return_pane = self.active_pane;
        self.inspector_open = true;
        self.active_pane = Pane::Inspector;
        self.reconcile_inspector();
    }

    fn reconcile_inspector(&mut self) {
        if let Some(id) = self.selected_document_id()
            && self.inspector_target != Some(id)
        {
            self.inspector_target = Some(id);
            self.inspector_viewport = ReviewViewport::default();
        }
    }

    pub(super) fn close_inspector(&mut self) -> bool {
        if !self.inspector_open && self.active_pane != Pane::Inspector {
            return false;
        }
        self.inspector_open = false;
        if self.active_pane == Pane::Inspector {
            self.active_pane = self.inspector_return_pane;
        }
        true
    }

    pub(super) fn effective_primary_pane(&self) -> Pane {
        if self.active_pane == Pane::Inspector {
            self.inspector_return_pane
        } else {
            self.active_pane
        }
    }

    pub(super) fn selected_work_item(&self) -> Option<&QueryRow> {
        let page = self.page.as_ref()?.as_ref().ok()?;
        let id = match self.effective_primary_pane() {
            Pane::List => self.list_selected?,
            Pane::Tree => match self.tree_selected? {
                TreeTarget::WorkItem(id) => id,
                TreeTarget::Project(_) | TreeTarget::Independent => return None,
            },
            Pane::Board => self.board_selected?,
            Pane::Inspector => return None,
        };
        page_rows(page).find(|row| row.id == id)
    }

    pub(super) fn selected_project(&self, outline: Option<&[OutlineItem]>) -> Option<ProjectMeta> {
        let project_id = match self.effective_primary_pane() {
            Pane::Tree => match self.tree_selected {
                Some(TreeTarget::Project(id)) => Some(id),
                _ => None,
            },
            _ => None,
        }?;
        find_project_meta(project_id, outline)
    }

    pub(super) fn selected_document_id(&self) -> Option<Id> {
        if let Some(row) = self.selected_work_item() {
            return Some(row.id);
        }
        if self.effective_primary_pane() == Pane::Tree
            && let Some(TreeTarget::Project(id)) = self.tree_selected
        {
            return Some(id);
        }
        None
    }

    pub(super) fn focused_work_focus(&self) -> Option<WorkFocus> {
        let row = self.selected_work_item()?;
        Some(WorkFocus {
            row: 0,
            id: row.id,
            title: row.title.clone(),
            revision: row.revision.clone(),
            status: row.status,
            source: row.source,
        })
    }

    pub(super) fn quick_capture_destination(
        &self,
        outline: Option<&[OutlineItem]>,
    ) -> Result<Option<WorkItemDestination>> {
        let unavailable = || {
            anyhow::anyhow!(
                "Capture destination is loading or unavailable · select List for independent capture"
            )
        };
        let project_destination = |id| {
            let project = find_project_meta(id, outline).ok_or_else(unavailable)?;
            Ok(Some(WorkItemDestination {
                placement: WorkItemPlacement::Project(id),
                title: project.title,
                revision: project.revision,
            }))
        };
        if self.effective_primary_pane() == Pane::Tree {
            match self.tree_selected {
                Some(TreeTarget::Project(id)) => return project_destination(id),
                Some(TreeTarget::WorkItem(id)) => {
                    let row = self.selected_work_item().ok_or_else(unavailable)?;
                    return Ok(Some(WorkItemDestination {
                        placement: WorkItemPlacement::Parent(id),
                        title: row.title.clone(),
                        revision: row.revision.clone(),
                    }));
                }
                Some(TreeTarget::Independent) => return Ok(None),
                None if outline.is_none() || self.page.is_none() => return Err(unavailable()),
                None => {}
            }
        }
        self.project_scope
            .as_ref()
            .map_or(Ok(None), |(id, _)| project_destination(*id))
    }

    pub(super) fn navigate(&mut self, key: KeyCode, outline: Option<&[OutlineItem]>) {
        if self.active_pane == Pane::Inspector {
            self.inspector_viewport.scroll(key);
            return;
        }
        let Some(Ok(page)) = &self.page else { return };
        match self.active_pane {
            Pane::List => {
                let ids: Vec<Id> = page_rows(page).map(|row| row.id).collect();
                if ids.is_empty() {
                    self.list_selected = None;
                    return;
                }
                let current = ids
                    .iter()
                    .position(|id| Some(*id) == self.list_selected)
                    .unwrap_or(0);
                let next = navigate_row(key, current, ids.len());
                self.list_selected = ids.get(next).copied();
            }
            Pane::Tree => {
                let rows = build_tree_rows(page, outline, &self.tree_collapsed);
                if rows.is_empty() {
                    self.tree_selected = None;
                    return;
                }
                let current = rows
                    .iter()
                    .position(|row| Some(row.target) == self.tree_selected)
                    .unwrap_or(0);
                match key {
                    KeyCode::Left | KeyCode::Char('h') => match rows[current].target {
                        TreeTarget::Project(id) => {
                            self.tree_collapsed.insert(id);
                        }
                        TreeTarget::WorkItem(id) => {
                            let has_children =
                                page_rows(page).any(|candidate| candidate.parent_id == Some(id));
                            if has_children && !self.tree_collapsed.contains(&id) {
                                self.tree_collapsed.insert(id);
                            } else if let Some(row) = page_rows(page).find(|r| r.id == id) {
                                if let Some(parent_id) = row.parent_id
                                    && rows
                                        .iter()
                                        .any(|r| r.target == TreeTarget::WorkItem(parent_id))
                                {
                                    self.tree_selected = Some(TreeTarget::WorkItem(parent_id));
                                } else if let Some(project_id) = row.project_id {
                                    self.tree_selected = Some(TreeTarget::Project(project_id));
                                }
                            }
                        }
                        TreeTarget::Independent => {}
                    },
                    KeyCode::Right | KeyCode::Char('l') => match rows[current].target {
                        TreeTarget::Project(id) | TreeTarget::WorkItem(id) => {
                            self.tree_collapsed.remove(&id);
                        }
                        TreeTarget::Independent => {}
                    },
                    other => {
                        let next = navigate_row(other, current, rows.len());
                        self.tree_selected = rows.get(next).map(|row| row.target);
                    }
                }
            }
            Pane::Board => {
                let columns = self.visible_columns_for(page);
                if columns.is_empty() {
                    return;
                }
                let col_idx = columns
                    .iter()
                    .position(|col| *col == self.board_column)
                    .unwrap_or(0);
                match key {
                    KeyCode::Left | KeyCode::Char('h') => {
                        let next_col = columns[col_idx.saturating_sub(1)];
                        self.select_board_column(next_col);
                    }
                    KeyCode::Right | KeyCode::Char('l') => {
                        let next_col = columns[(col_idx + 1).min(columns.len() - 1)];
                        self.select_board_column(next_col);
                    }
                    other => {
                        let ids: Vec<Id> = page_rows(page)
                            .filter(|row| BoardColumn::from_status(row.status) == self.board_column)
                            .map(|row| row.id)
                            .collect();
                        if ids.is_empty() {
                            self.board_selected = None;
                            return;
                        }
                        let current = ids
                            .iter()
                            .position(|id| Some(*id) == self.board_selected)
                            .unwrap_or(0);
                        let next = navigate_row(other, current, ids.len());
                        if let Some(&id) = ids.get(next) {
                            self.board_selected = Some(id);
                            self.board_selected_by_col.insert(self.board_column, id);
                        }
                    }
                }
            }
            Pane::Inspector => {}
        }
    }

    pub(super) fn focus_board_card(&mut self, id: Id, status: WorkItemStatus) {
        let column = BoardColumn::from_status(status);
        self.board_column = column;
        self.board_selected = Some(id);
        self.board_selected_by_col.insert(column, id);
    }

    fn select_board_column(&mut self, column: BoardColumn) {
        let Some(Ok(page)) = &self.page else { return };
        self.board_column = column;
        let ids: Vec<Id> = page_rows(page)
            .filter(|row| BoardColumn::from_status(row.status) == column)
            .map(|row| row.id)
            .collect();
        self.board_selected = self
            .board_selected_by_col
            .get(&column)
            .copied()
            .filter(|id| ids.contains(id))
            .or_else(|| ids.first().copied());
        if let Some(id) = self.board_selected {
            self.board_selected_by_col.insert(column, id);
        }
    }

    fn visible_columns_for(&self, page: &QueryResult) -> Vec<BoardColumn> {
        let mut columns = BoardColumn::PRIMARY.to_vec();
        if page_rows(page).any(|row| row.status == WorkItemStatus::Cancelled) {
            columns.push(BoardColumn::Cancelled);
        }
        if page_rows(page).any(|row| row.status == WorkItemStatus::Archived) {
            columns.push(BoardColumn::Archived);
        }
        columns
    }

    pub(super) fn project(
        &self,
        outline: Option<&[OutlineItem]>,
        keys: &Keymap,
        view: super::View,
        can_undo: bool,
    ) -> WorkspaceProjection<'_> {
        let label = |id| {
            keys.command_label(Mode::Normal, KeyScope::View(view), id)
                .unwrap_or_else(|| "—".into())
        };
        let pane_keys = [
            CommandId::PaneList,
            CommandId::PaneTree,
            CommandId::PaneBoard,
            CommandId::PaneInspector,
        ]
        .map(label);
        let complete = self
            .selected_work_item()
            .is_some_and(|row| row.source == WorkItemSource::Native && row.status.is_active());
        let back_hint = if self.inspector_open {
            "Esc back"
        } else if self.project_scope.is_some() {
            "Esc scope"
        } else {
            "Esc Month"
        };
        let compact_hint = if self.active_pane == Pane::Inspector {
            format!("{back_hint} · ↑↓ scroll")
        } else if complete {
            format!(
                "{back_hint} · {} done · {} next",
                label(CommandId::WorkComplete),
                label(CommandId::PaneNext)
            )
        } else {
            format!("{back_hint} · {} next", label(CommandId::PaneNext))
        };
        let compact_hints = [
            compact_hint,
            format!("{back_hint} · {} next", label(CommandId::PaneNext)),
            back_hint.into(),
        ];
        let mut hints = vec![
            format!("{} capture", label(CommandId::QuickCapture)),
            format!("{} views", label(CommandId::WorkspaceViews)),
        ];
        if self.selected_work_item().is_some() {
            hints.insert(0, format!("{} edit", label(CommandId::WorkProperties)));
        }
        if complete {
            hints.insert(0, format!("{} complete", label(CommandId::WorkComplete)));
        }
        if keys.palette {
            hints.push("F5 palette".into());
        }
        if can_undo {
            hints.push(format!("{} undo", label(CommandId::WorkUndo)));
        }
        if self.active_pane == Pane::Inspector {
            hints.insert(0, back_hint.into());
        }
        let hint = hints.join(" · ");
        let query_label = self.query_label();
        let project_scope_title = self.project_scope.as_ref().map(|(_, title)| title.clone());
        let (
            query_state,
            total_items,
            has_more,
            list_rows,
            list_selected,
            tree_rows,
            tree_selected,
            board_columns,
            board_active_column,
            inspector_title,
            inspector_text,
        ) = match &self.page {
            None => (
                QueryState::Loading,
                0,
                false,
                Vec::new(),
                0,
                Vec::new(),
                0,
                Vec::new(),
                0,
                " Inspector ".to_owned(),
                "Loading WorkItems…".to_owned(),
            ),
            Some(Err(error)) => (
                QueryState::Error(error.clone()),
                0,
                false,
                Vec::new(),
                0,
                Vec::new(),
                0,
                Vec::new(),
                0,
                " Inspector ".to_owned(),
                format!("Query failed · {error}"),
            ),
            Some(Ok(page)) => {
                let project_titles = project_title_map(outline);
                let total = page_rows(page).count();
                let (list_rows, list_selected) =
                    build_list_rows(page, &project_titles, self.list_selected);
                let tree_rows = build_tree_rows(page, outline, &self.tree_collapsed);
                let tree_selected = tree_rows
                    .iter()
                    .position(|row| Some(row.target) == self.tree_selected)
                    .unwrap_or(0);
                let columns = self.visible_columns_for(page);
                let active_col_idx = columns
                    .iter()
                    .position(|col| *col == self.board_column)
                    .unwrap_or(0);
                let scrolls = self.board_scroll_by_col.borrow();
                let board_columns = columns
                    .iter()
                    .map(|&column| {
                        let cards: Vec<BoardCard> = page_rows(page)
                            .filter(|row| BoardColumn::from_status(row.status) == column)
                            .map(|row| BoardCard {
                                id: row.id,
                                label: format_board_card(row),
                                blocked: matches!(row.readiness, WorkItemReadiness::Blocked { .. }),
                            })
                            .collect();
                        let target_id = if column == self.board_column {
                            self.board_selected
                                .or_else(|| self.board_selected_by_col.get(&column).copied())
                        } else {
                            self.board_selected_by_col.get(&column).copied()
                        };
                        let selected = target_id
                            .and_then(|id| cards.iter().position(|card| card.id == id))
                            .unwrap_or(0);
                        BoardColumnView {
                            column,
                            cards,
                            selected,
                            scroll: scrolls.get(&column).copied().unwrap_or_default(),
                        }
                    })
                    .collect();
                drop(scrolls);
                let (inspector_title, inspector_text) =
                    self.build_inspector(page, outline, &project_titles);
                (
                    QueryState::Ready,
                    total,
                    page.has_more,
                    list_rows,
                    list_selected,
                    tree_rows,
                    tree_selected,
                    board_columns,
                    active_col_idx,
                    inspector_title,
                    inspector_text,
                )
            }
        };

        WorkspaceProjection {
            active_pane: self.active_pane,
            primary_pane: self.effective_primary_pane(),
            inspector_open: self.inspector_open,
            query_label,
            project_scope_title,
            query_state,
            total_items,
            has_more,
            list_rows,
            list_selected,
            list_scroll: &self.list_scroll,
            tree_rows,
            tree_selected,
            tree_scroll: &self.tree_scroll,
            board_columns,
            board_active_column,
            board_scrolls: &self.board_scroll_by_col,
            inspector_title,
            inspector_text,
            inspector_viewport: &self.inspector_viewport,
            hint,
            compact_hints,
            pane_keys,
        }
    }

    fn build_inspector(
        &self,
        page: &QueryResult,
        outline: Option<&[OutlineItem]>,
        project_titles: &BTreeMap<Id, String>,
    ) -> (String, String) {
        if let Some(row) = self.selected_work_item() {
            let mut text = String::new();
            text.push_str("Title: ");
            append_review_line(&mut text, &row.title);
            let _ = write!(
                text,
                "\nUUID: {}\nSource: {}\nStatus: {}\nPriority: {:?}",
                row.id,
                source_label(row.source),
                row.status.as_str(),
                row.priority
            );
            match &row.readiness {
                WorkItemReadiness::Ready => text.push_str("\nReadiness: ready"),
                WorkItemReadiness::NotApplicable => text.push_str("\nReadiness: n/a"),
                WorkItemReadiness::Blocked { prerequisite_ids } => {
                    let _ = write!(
                        text,
                        "\nReadiness: blocked ({} unmet)",
                        prerequisite_ids.len()
                    );
                    for prereq in prerequisite_ids {
                        let _ = write!(text, "\n  prereq: {prereq}");
                    }
                }
            }
            match row.project_id {
                Some(project_id) => {
                    let name = project_titles
                        .get(&project_id)
                        .map_or("Project", String::as_str);
                    text.push_str("\nProject: ");
                    append_review_line(&mut text, name);
                    let _ = write!(text, " ({project_id})");
                }
                None => text.push_str("\nProject: Independent"),
            }
            if let Some(parent_id) = row.parent_id {
                let parent_title = page_rows(page)
                    .find(|candidate| candidate.id == parent_id)
                    .map(|candidate| candidate.title.as_str());
                text.push_str("\nParent: ");
                if let Some(title) = parent_title {
                    append_review_line(&mut text, title);
                    let _ = write!(text, " ({parent_id})");
                } else {
                    let _ = write!(text, "{parent_id}");
                }
            }
            if let Some(deadline) = row.deadline {
                let value = match deadline {
                    Deadline::Date { value } => value.to_string(),
                    Deadline::DateTime(moment) => moment.fixed_offset().to_rfc3339(),
                };
                let _ = write!(text, "\nDeadline: {value}");
            }
            if let Some(minutes) = row.estimated_minutes {
                let _ = write!(text, "\nEstimate: {minutes}m");
            }
            if let Some(start) = row.planned_start {
                let end = row
                    .planned_end
                    .map_or_else(String::new, |end: DateTime<chrono::FixedOffset>| {
                        format!(" → {}", end.to_rfc3339())
                    });
                let _ = write!(text, "\nPlanned: {}{end}", start.to_rfc3339());
            }
            if !row.tags.is_empty() {
                text.push_str("\nTags: ");
                for (index, tag) in row.tags.iter().enumerate() {
                    if index > 0 {
                        text.push_str(", ");
                    }
                    append_review_line(&mut text, tag);
                }
            }
            let _ = write!(text, "\nRevision: {}\n\nEsc back", row.revision);
            return (" Inspector · WorkItem ".to_owned(), text);
        }
        if let Some(project) = self.selected_project(outline) {
            let matching: Vec<_> = page_rows(page)
                .filter(|row| row.project_id == Some(project.id))
                .collect();
            let todo = matching
                .iter()
                .filter(|r| r.status == WorkItemStatus::Todo)
                .count();
            let active = matching
                .iter()
                .filter(|r| {
                    matches!(
                        r.status,
                        WorkItemStatus::InProgress | WorkItemStatus::WaitingReview
                    )
                })
                .count();
            let done = matching
                .iter()
                .filter(|r| r.status == WorkItemStatus::Completed)
                .count();
            let mut text = String::new();
            text.push_str("Project: ");
            append_review_line(&mut text, &project.title);
            let _ = write!(
                text,
                "\nUUID: {}\nRevision: {}\nQuery items: {} (todo {todo} · active {active} · done {done})\n\nEsc back",
                project.id,
                project.revision,
                matching.len()
            );
            return (" Inspector · Project ".to_owned(), text);
        }
        (
            " Inspector ".to_owned(),
            "Select a WorkItem or Project to inspect".to_owned(),
        )
    }
}

impl State {
    pub(super) fn poll_task_workspace(
        &mut self,
        vault: &Workspace,
        paths: &WorkspacePaths,
    ) -> bool {
        if !self.view.uses_task_workspace() {
            return false;
        }
        let missing = self.workspace_outline.is_none();
        // List and Board can paint their bounded page before the full Outline
        // occupies the Daemon connection lane. Tree needs Outline immediately.
        let workspace = self.pane_workspace();
        let needs_outline =
            workspace.page.is_some() || workspace.effective_primary_pane() == Pane::Tree;
        let outline = self
            .workspace_outline
            .take()
            .or_else(|| needs_outline.then(|| vault.outline().ok()).flatten());
        let arrived = missing && outline.is_some();
        let workspace = self.pane_workspace_mut();
        let changed = workspace.poll(vault, paths, outline.as_deref().map(Vec::as_slice));
        if let Some(rows) = outline.as_deref().map(Vec::as_slice).filter(|_| arrived) {
            workspace.reconcile_tree(rows);
        }
        self.workspace_outline = outline;
        changed || arrived
    }

    pub(super) fn navigate_panes(&mut self, code: KeyCode) {
        let outline = self.workspace_outline.clone();
        let workspace = self.pane_workspace_mut();
        workspace.navigate(code, outline.as_deref().map(Vec::as_slice));
        workspace.reconcile_inspector();
    }

    pub(super) fn handle_panes(
        &mut self,
        key: crossterm::event::KeyEvent,
        vault: &Workspace,
    ) -> Action {
        let press = key.kind == crossterm::event::KeyEventKind::Press;
        match key.code {
            KeyCode::Esc if press => {
                if !self.pane_workspace_mut().close_inspector()
                    && !self.pane_workspace_mut().clear_project_scope()
                {
                    self.switch(super::View::Month, vault);
                }
                self.message.clear();
            }
            KeyCode::Enter if press => self.pane_workspace_mut().open_or_focus_inspector(),
            code => self.navigate_panes(code),
        }
        Action::Continue
    }

    pub(super) fn execute_workspace(&mut self, id: CommandId) -> Action {
        use CommandId as Cmd;
        match id {
            Cmd::PaneList => self.pane_workspace_mut().set_pane(Pane::List),
            Cmd::PaneTree => self.pane_workspace_mut().set_pane(Pane::Tree),
            Cmd::PaneBoard => self.pane_workspace_mut().set_pane(Pane::Board),
            Cmd::PaneInspector => self.pane_workspace_mut().set_pane(Pane::Inspector),
            Cmd::PaneNext | Cmd::PanePrevious => {
                self.pane_workspace_mut().cycle_pane(id == Cmd::PaneNext);
            }
            Cmd::WorkspaceViews => return Action::OpenWorkspaceViews,
            Cmd::WorkspaceScope => {
                let project = self
                    .pane_workspace()
                    .selected_project(self.workspace_outline.as_deref().map(Vec::as_slice));
                self.message = if let Some(project) = project {
                    self.pane_workspace_mut()
                        .toggle_project_scope(project.id, project.title)
                } else if self.pane_workspace_mut().clear_project_scope() {
                    "Project filter cleared".into()
                } else {
                    "Select a Project in Tree first".into()
                };
            }
            Cmd::QuickCapture => {
                match self
                    .pane_workspace()
                    .quick_capture_destination(self.workspace_outline.as_deref().map(Vec::as_slice))
                {
                    Ok(destination) => {
                        self.message.clear();
                        self.overlay =
                            Overlay::CreateForm(super::creation::Form::work_item(destination));
                    }
                    Err(error) => self.message = error.to_string(),
                }
            }
            Cmd::WorkProperties => {
                match self
                    .pane_workspace()
                    .selected_work_item()
                    .ok_or("Select a WorkItem first")
                    .and_then(super::work_item_edit::Form::new)
                {
                    Ok(form) => {
                        self.message.clear();
                        self.overlay = Overlay::WorkItemEdit(form);
                    }
                    Err(reason) => self.message = reason.into(),
                }
            }
            Cmd::WorkUndo => self.open_undo_confirm(),
            _ => unreachable!("workspace command"),
        }
        self.pane_workspace_mut().reconcile_inspector();
        Action::Continue
    }

    pub(super) fn open_workspace_views(&mut self, paths: &WorkspacePaths) {
        let catalog = Catalog::read(paths);
        self.overlay = Overlay::WorkspaceViews(SavedViewChooser::new(
            catalog.as_ref().ok(),
            self.pane_workspace().current_saved_id(),
        ));
        self.message = catalog.err().map_or_else(String::new, |error| {
            format!("Saved Views unavailable · {error:#}")
        });
    }
}

fn page_rows(page: &QueryResult) -> impl Iterator<Item = &QueryRow> {
    page.groups.iter().flat_map(|group| group.rows.iter())
}

fn project_title_map(outline: Option<&[OutlineItem]>) -> BTreeMap<Id, String> {
    outline
        .unwrap_or_default()
        .iter()
        .filter(|row| row.is_project())
        .map(|row| (row.id, row.title.clone()))
        .collect()
}

fn find_project_meta(id: Id, outline: Option<&[OutlineItem]>) -> Option<ProjectMeta> {
    outline?
        .iter()
        .find(|row| row.is_project() && row.id == id)
        .map(|row| ProjectMeta {
            id: row.id,
            title: row.title.clone(),
            revision: row.revision.clone(),
        })
}

fn source_label(source: WorkItemSource) -> &'static str {
    match source {
        WorkItemSource::Native => "native",
        WorkItemSource::LegacyTask => "legacy-task",
        WorkItemSource::LegacyWorkUnit => "legacy-work-unit",
    }
}

fn priority_tag(priority: Priority) -> &'static str {
    match priority {
        Priority::Low => "L",
        Priority::Normal => "N",
        Priority::High => "H",
        Priority::Urgent => "U",
    }
}

fn status_symbol(status: WorkItemStatus) -> &'static str {
    match status {
        WorkItemStatus::Todo => "○",
        WorkItemStatus::InProgress => "◐",
        WorkItemStatus::WaitingReview => "◑",
        WorkItemStatus::Completed => "●",
        WorkItemStatus::Cancelled => "×",
        WorkItemStatus::Archived => "▣",
    }
}

fn format_board_card(row: &QueryRow) -> String {
    let blocked = if matches!(row.readiness, WorkItemReadiness::Blocked { .. }) {
        "! "
    } else {
        ""
    };
    let due = row
        .deadline
        .map(|deadline| match deadline {
            Deadline::Date { value } => format!(" · {value}"),
            Deadline::DateTime(moment) => {
                format!(" · {}", moment.fixed_offset().format("%m-%d %H:%M"))
            }
        })
        .unwrap_or_default();
    format!(
        "{blocked}[{}] {}{due}",
        priority_tag(row.priority),
        row.title.replace(char::is_control, " ")
    )
}

fn build_list_rows(
    page: &QueryResult,
    project_titles: &BTreeMap<Id, String>,
    selected_id: Option<Id>,
) -> (Vec<ListItemRow>, usize) {
    let mut rows = Vec::new();
    let mut selected = 0;
    for group in &page.groups {
        if let Some(key) = group.key {
            let heading = match key {
                GroupKey::Project { value: Some(id) } => project_titles.get(&id).map_or_else(
                    || format!("Project {id}"),
                    |title| format!("Project · {title}"),
                ),
                GroupKey::Project { value: None } => "Independent".into(),
                GroupKey::Status { value } => format!("Status · {}", value.as_str()),
                GroupKey::Priority { value } => format!("Priority · {value:?}"),
            };
            rows.push(ListItemRow {
                heading: true,
                label: heading.replace(char::is_control, " "),
            });
        }
        for row in &group.rows {
            if Some(row.id) == selected_id {
                selected = rows.len();
            }
            let blocked = match &row.readiness {
                WorkItemReadiness::Blocked { prerequisite_ids } => {
                    format!(" !blk({})", prerequisite_ids.len())
                }
                _ => String::new(),
            };
            let due = row
                .deadline
                .map(|deadline| match deadline {
                    Deadline::Date { value } => format!(" · {value}"),
                    Deadline::DateTime(moment) => {
                        format!(" · {}", moment.fixed_offset().format("%Y-%m-%d %H:%M"))
                    }
                })
                .unwrap_or_default();
            rows.push(ListItemRow {
                heading: false,
                label: format!(
                    "{} [{}] {}{blocked}{due}",
                    status_symbol(row.status),
                    priority_tag(row.priority),
                    row.title.replace(char::is_control, " "),
                ),
            });
        }
    }
    if page.has_more {
        rows.push(ListItemRow {
            heading: true,
            label: "More matches · Narrow the query".into(),
        });
    }
    (rows, selected)
}

fn build_tree_rows(
    page: &QueryResult,
    outline: Option<&[OutlineItem]>,
    collapsed: &BTreeSet<Id>,
) -> Vec<TreeItemRow> {
    let all_rows: Vec<&QueryRow> = page_rows(page).collect();
    let mut projects: Vec<(Id, String)> = outline
        .unwrap_or_default()
        .iter()
        .filter(|row| row.is_project())
        .map(|row| (row.id, row.title.clone()))
        .collect();
    for row in &all_rows {
        if let Some(project_id) = row.project_id
            && !projects.iter().any(|(id, _)| *id == project_id)
        {
            projects.push((project_id, format!("Project {}", short_id(project_id))));
        }
    }

    let mut result = Vec::new();
    for (project_id, title) in projects {
        let project_rows: Vec<&QueryRow> = all_rows
            .iter()
            .copied()
            .filter(|row| row.project_id == Some(project_id))
            .collect();
        let is_collapsed = collapsed.contains(&project_id);
        let marker = if project_rows.is_empty() {
            "·"
        } else if is_collapsed {
            "▸"
        } else {
            "▾"
        };
        result.push(TreeItemRow {
            target: TreeTarget::Project(project_id),
            label: format!(
                "{marker} {} ({})",
                title.replace(char::is_control, " "),
                project_rows.len()
            ),
            is_project: true,
            blocked: false,
        });
        if !is_collapsed {
            push_work_subtree(&project_rows, 1, collapsed, &mut result);
        }
    }

    let independent: Vec<&QueryRow> = all_rows
        .iter()
        .copied()
        .filter(|row| row.project_id.is_none())
        .collect();
    if !independent.is_empty() {
        result.push(TreeItemRow {
            target: TreeTarget::Independent,
            label: format!("▾ Independent ({})", independent.len()),
            is_project: true,
            blocked: false,
        });
        push_work_subtree(&independent, 1, collapsed, &mut result);
    }
    result
}

fn push_work_subtree(
    scope_rows: &[&QueryRow],
    base_depth: usize,
    collapsed: &BTreeSet<Id>,
    out: &mut Vec<TreeItemRow>,
) {
    let ids: BTreeSet<Id> = scope_rows.iter().map(|row| row.id).collect();
    let mut children_by_parent: BTreeMap<Id, Vec<&QueryRow>> = BTreeMap::new();
    let mut roots = Vec::new();
    for &row in scope_rows {
        if let Some(parent_id) = row.parent_id
            && ids.contains(&parent_id)
        {
            children_by_parent.entry(parent_id).or_default().push(row);
        } else {
            roots.push(row);
        }
    }
    let mut visited = BTreeSet::new();
    for root in roots {
        visit_tree_row(
            root,
            base_depth,
            &children_by_parent,
            collapsed,
            &mut visited,
            out,
        );
    }
}

fn visit_tree_row(
    row: &QueryRow,
    depth: usize,
    children_by_parent: &BTreeMap<Id, Vec<&QueryRow>>,
    collapsed: &BTreeSet<Id>,
    visited: &mut BTreeSet<Id>,
    out: &mut Vec<TreeItemRow>,
) {
    if !visited.insert(row.id) {
        return;
    }
    let children = children_by_parent
        .get(&row.id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let is_collapsed = collapsed.contains(&row.id);
    let indent = "  ".repeat(depth.min(6));
    let depth_prefix = if depth > 6 {
        format!("[d{depth}] ")
    } else {
        String::new()
    };
    let branch = if children.is_empty() {
        status_symbol(row.status)
    } else if is_collapsed {
        "▸"
    } else {
        "▾"
    };
    let blocked = matches!(row.readiness, WorkItemReadiness::Blocked { .. });
    let blocked_mark = if blocked { "! " } else { "" };
    out.push(TreeItemRow {
        target: TreeTarget::WorkItem(row.id),
        label: format!(
            "{indent}{depth_prefix}{branch} {blocked_mark}{}",
            row.title.replace(char::is_control, " ")
        ),
        is_project: false,
        blocked,
    });
    if !is_collapsed {
        for child in children {
            visit_tree_row(
                child,
                depth + 1,
                children_by_parent,
                collapsed,
                visited,
                out,
            );
        }
    }
}

fn short_id(id: Id) -> String {
    let text = id.to_string();
    text.get(..8).unwrap_or(&text).to_owned()
}
