//! Explicit local Markdown adapter for the classic CLI, TUI and read-only
//! Markdown MCP tools. The default client and desktop do not enable this.
//! Keep the application's typed records and revision-checked operations:
//! converting a partially published write to a generic error loses recovery
//! information. Nothing here automatically falls back from a daemon request.
use anyhow::Result;
use chrono_tz::Tz;
use std::path::Path;

pub use mcbtodo_application::{
    CalendarEventDraft, CalendarItem, CompletionExportEntry, InboxSummary, MAX_BODY_BYTES,
    MAX_TITLE_CHARS, OutlineItem, ProjectPlan, ProjectSummary, VaultQueries as Queries,
    WorkUnitSummary, WorkflowUseCases, deadline_edit_context, document_revision_in_snapshot,
    graph_diff, preview_work_unit_dependency_change, project_calendar, project_inbox,
    project_outline, project_revision_in_snapshot, project_work_unit_graph, scheduling,
    work_item_batch, work_item_evidence_in_snapshot, work_query, work_unit_completion_context,
};
pub use mcbtodo_vault::{PersistedDocument, Revision, Vault, VaultWatcher, WriteError};

/// A local operation keeps the explicitly selected root and civil time zone.
/// This binding is never obtained from a session ticket or a failed write.
#[derive(Clone, Copy)]
pub struct LocalMarkdown<'a> {
    root: &'a Path,
    zone: Tz,
}

impl<'a> LocalMarkdown<'a> {
    pub fn new(root: &'a Path, zone: Tz) -> Self {
        Self { root, zone }
    }
    pub fn snapshot(self) -> Result<Vault> {
        Vault::load(self.root, self.zone)
    }
    pub fn queries(self) -> Queries {
        Queries::new(self.root, self.zone)
    }
    pub fn commands(self) -> mcbtodo_application::VaultCommands {
        mcbtodo_application::VaultCommands::new(self.root, self.zone)
    }
}
