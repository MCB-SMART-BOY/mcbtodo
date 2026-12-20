use std::{fmt::Write as _, path::Path};

use mcbtodo_client::daemon_client;
use mcbtodo_client::markdown_local::{
    LocalMarkdown,
    work_item_batch::{
        BatchCommit, BatchDisposition, BatchReview, Confirmation, Preview, Selection,
    },
};
use mcbtodo_domain::{Id, WorkItemBatchChange, WorkItemDestination, WorkItemStatus};
use mcbtodo_platform::WorkspacePaths;

use super::{State, Workspace, review::ReviewViewport, work_query::split};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum BatchCommand {
    Preview(WorkItemBatchChange),
    Clear,
}

pub(super) fn parse(input: &str) -> Result<BatchCommand, String> {
    use WorkItemBatchChange::{Move, Patch, Status};
    let (verb, tail) = split(input);
    let tail = tail.trim();
    match verb {
        "clear" if tail.is_empty() => Ok(BatchCommand::Clear),
        "patch" => serde_json::from_str(tail)
            .map(|patch| BatchCommand::Preview(Patch { patch }))
            .map_err(|error| format!("Invalid property patch · {error}")),
        "status" => serde_json::from_value(serde_json::Value::String(tail.into()))
            .map(|status| BatchCommand::Preview(Status { status }))
            .map_err(|_| {
                "Use todo, in_progress, waiting_review, completed, cancelled or archived".into()
            }),
        "restore" if tail.is_empty() => Ok(BatchCommand::Preview(Status {
            status: WorkItemStatus::Todo,
        })),
        "move" => {
            let (kind, id) = split(tail);
            let parse_id = || {
                id.trim()
                    .parse::<Id>()
                    .map_err(|_| "Invalid destination UUID")
            };
            let destination = match kind {
                "independent" if id.is_empty() => WorkItemDestination::Independent,
                "project" => WorkItemDestination::Project { id: parse_id()? },
                "parent" => WorkItemDestination::Parent { id: parse_id()? },
                _ => {
                    return Err(
                        "Usage: work-batch move independent|project UUID|parent UUID".into(),
                    );
                }
            };
            Ok(BatchCommand::Preview(Move { destination }))
        }
        _ => {
            Err("Usage: work-batch patch JSON|status STATUS|restore|move DESTINATION|clear".into())
        }
    }
}

pub(super) struct Review {
    pub(super) viewport: ReviewViewport,
    pub(super) text: String,
    approval: Option<Confirmation>,
}

impl Review {
    fn new(text: String, approval: Option<Confirmation>) -> Self {
        Self {
            viewport: ReviewViewport::default(),
            text: text
                .chars()
                .map(|ch| {
                    if ch.is_control() && ch != '\n' {
                        ' '
                    } else {
                        ch
                    }
                })
                .collect(),
            approval,
        }
    }

    pub(super) fn can_confirm(&self) -> bool {
        self.approval.is_some()
    }

    pub(super) fn take_confirmation(&mut self) -> Option<Confirmation> {
        self.approval.take()
    }
}

fn review_rows(text: &mut String, review: &BatchReview) {
    fn scope(id: Option<Id>) -> String {
        id.map_or_else(|| "—".into(), |id| id.to_string())
    }

    for row in &review.rows {
        let _ = writeln!(text, "\n{} · {}", row.id, row.title);
        if let Some(error) = &row.error {
            let _ = writeln!(text, "{error}");
        } else if row.current_revision == row.next_revision {
            let _ = writeln!(text, "Unchanged");
        } else if let (Some(before), Some(after)) = (&row.before, &row.after) {
            for change in &row.property_changes {
                let _ = writeln!(
                    text,
                    "{} {} → {}",
                    change.field, change.before, change.after
                );
            }
            if before.status != after.status {
                let _ = writeln!(
                    text,
                    "Status {} → {}",
                    before.status.as_str(),
                    after.status.as_str()
                );
            }
            if before.parent_id != after.parent_id {
                let _ = writeln!(
                    text,
                    "Parent {} → {}",
                    scope(before.parent_id),
                    scope(after.parent_id)
                );
            }
            if before.project_id != after.project_id {
                let _ = writeln!(
                    text,
                    "Project {} → {}",
                    scope(before.project_id),
                    scope(after.project_id)
                );
            }
            if row.descendants_affected > 0 {
                let _ = writeln!(
                    text,
                    "{} descendants change Project or depth",
                    row.descendants_affected
                );
            }
        }
        let _ = writeln!(text, "Displayed revision {}", row.displayed_revision);
        if let Some(current) = &row.current_revision
            && current != &row.displayed_revision
        {
            let _ = writeln!(text, "Current revision {current}");
        }
        if let Some(next) = &row.next_revision
            && next != &row.displayed_revision
        {
            let _ = writeln!(text, "Proposed revision {next}");
        }
    }
}

fn preview_text(preview: &Preview) -> String {
    let mut text = if preview.review.approval.is_some() {
        format!("Batch preview · {} selected", preview.review.rows.len())
    } else {
        "Batch preview rejected · no selected documents written".into()
    };
    let change = serde_json::to_string(&preview.selection.change).expect("batch change");
    let _ = writeln!(text, "\nChange {change}");
    review_rows(&mut text, &preview.review);
    text
}

fn receipt_text(receipt: BatchCommit) -> String {
    let ok = receipt.succeeded();
    match receipt {
        BatchCommit::Rejected { reason, review } => {
            let mut text = reason;
            review_rows(&mut text, &review);
            text
        }
        BatchCommit::Finished { outcomes } => {
            let mut text = if ok {
                "Batch finished".to_string()
            } else {
                "Batch stopped · inspect receipt and refresh before retry".into()
            };
            for (id, outcome) in outcomes {
                let label = match outcome {
                    BatchDisposition::Published { revision } => format!("Published · {revision}"),
                    BatchDisposition::Unchanged { revision } => format!("Unchanged · {revision}"),
                    BatchDisposition::PublishedUnconfirmed { revision } => {
                        format!("Published · durability unconfirmed · {revision}")
                    }
                    BatchDisposition::Failed { error } => format!("Failed · {error}"),
                    BatchDisposition::Skipped => "Skipped".into(),
                };
                let _ = writeln!(text, "\n{id}\n{label}");
            }
            text
        }
    }
}

impl State {
    pub(super) fn preview_work_item_batch(
        &mut self,
        root: &Path,
        vault: &Workspace,
        paths: &WorkspacePaths,
        selection: Selection,
    ) {
        let targets: Vec<_> = selection.ids().map(|id| id.to_string()).collect();
        let result = match vault {
            Workspace::Daemon { .. } => daemon_client::preview_work_item_batch(paths, selection),
            Workspace::Local(local) => LocalMarkdown::new(root, local.timezone())
                .commands()
                .review_work_item_batch(selection),
        };
        let review = match result {
            Ok(preview) => Review::new(preview_text(&preview), preview.confirm().ok()),
            Err(error) => Review::new(
                format!("Batch preview failed · {error:#}\n{}", targets.join("\n")),
                None,
            ),
        };
        if let super::Overlay::WorkQuery(panel) = &mut self.overlay {
            panel.batch = Some(Box::new(review));
            self.message.clear();
        }
    }

    pub(super) fn commit_work_item_batch(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        confirmation: Confirmation,
    ) {
        let targets: Vec<_> = confirmation
            .selection
            .ids()
            .map(|id| id.to_string())
            .collect();
        let result = match vault {
            Workspace::Daemon { .. } => daemon_client::commit_work_item_batch(paths, confirmation),
            Workspace::Local(local) => LocalMarkdown::new(root, local.timezone())
                .commands()
                .commit_work_item_batch(confirmation, true),
        };
        self.reload(root, vault);
        if let super::Overlay::WorkQuery(panel) = &mut self.overlay {
            if result.as_ref().is_ok_and(BatchCommit::succeeded) {
                panel.clear_marks_quiet();
            }
            let text = match result {
                Ok(receipt) => receipt_text(receipt),
                Err(error) => format!(
                    "Batch confirmation failed · {error:#}\n{}",
                    targets.join("\n")
                ),
            };
            panel.batch = Some(Box::new(Review::new(text, None)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use mcbtodo_client::markdown_local::work_query::{
        QueryContext, ValidatedQuery, query_work_items,
    };
    use mcbtodo_domain::Priority;
    use mcbtodo_vault::{BatchRow, BatchValues};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn parse_handles_patch_status_restore_move_and_rejects_invalid_syntax() {
        assert!(matches!(
            parse(r#"patch {"priority":"urgent"}"#),
            Ok(BatchCommand::Preview(WorkItemBatchChange::Patch { .. }))
        ));
        assert_eq!(
            parse("status completed"),
            Ok(BatchCommand::Preview(WorkItemBatchChange::Status {
                status: WorkItemStatus::Completed
            }))
        );
        assert_eq!(
            parse("restore"),
            Ok(BatchCommand::Preview(WorkItemBatchChange::Status {
                status: WorkItemStatus::Todo
            }))
        );
        assert_eq!(parse("clear"), Ok(BatchCommand::Clear));
        assert_eq!(
            parse("move independent"),
            Ok(BatchCommand::Preview(WorkItemBatchChange::Move {
                destination: WorkItemDestination::Independent
            }))
        );
        let target = Id::from_u128(42);
        assert_eq!(
            parse(&format!("move project {target}")),
            Ok(BatchCommand::Preview(WorkItemBatchChange::Move {
                destination: WorkItemDestination::Project { id: target }
            }))
        );
        assert_eq!(
            parse(&format!("move parent {target}")),
            Ok(BatchCommand::Preview(WorkItemBatchChange::Move {
                destination: WorkItemDestination::Parent { id: target }
            }))
        );
        for bad in [
            "",
            "clear extra",
            "restore extra",
            "status unknown",
            "move independent extra",
            "move project not-a-uuid",
            "move nowhere",
            "patch {bad}",
        ] {
            assert!(parse(bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn receipt_and_preview_text_reflect_conflict_success_and_stopped_dispositions() {
        let a = Id::from_u128(1);
        let b = Id::from_u128(2);
        let c = Id::from_u128(3);
        let d = Id::from_u128(4);

        let stopped = receipt_text(BatchCommit::Finished {
            outcomes: vec![
                (
                    a,
                    BatchDisposition::Published {
                        revision: "1".repeat(64),
                    },
                ),
                (
                    b,
                    BatchDisposition::PublishedUnconfirmed {
                        revision: "2".repeat(64),
                    },
                ),
                (
                    c,
                    BatchDisposition::Failed {
                        error: "document changed".into(),
                    },
                ),
                (d, BatchDisposition::Skipped),
            ],
        });
        assert!(stopped.contains("Batch stopped · inspect receipt and refresh before retry"));
        assert!(stopped.contains(&a.to_string()) && stopped.contains("Published · "));
        assert!(stopped.contains(&b.to_string()) && stopped.contains("durability unconfirmed"));
        assert!(stopped.contains(&c.to_string()) && stopped.contains("Failed · document changed"));
        assert!(stopped.contains(&d.to_string()) && stopped.contains("Skipped"));

        let rejected = receipt_text(BatchCommit::Rejected {
            reason: "Batch conflict · no selected documents written".into(),
            review: BatchReview {
                rows: vec![BatchRow {
                    id: a,
                    title: "Target".into(),
                    displayed_revision: "a".repeat(64),
                    current_revision: Some("b".repeat(64)),
                    next_revision: None,
                    before: Some(BatchValues {
                        status: WorkItemStatus::Todo,
                        parent_id: None,
                        project_id: None,
                    }),
                    after: None,
                    property_changes: Vec::new(),
                    descendants_affected: 0,
                    error: Some("document changed since it was read".into()),
                }],
                approval: None,
            },
        });
        assert!(rejected.contains("Batch conflict · no selected documents written"));
        assert!(rejected.contains(&a.to_string()));
        assert!(rejected.contains(&format!("Displayed revision {}", "a".repeat(64))));
        assert!(rejected.contains(&format!("Current revision {}", "b".repeat(64))));
    }

    #[test]
    fn tui_mark_preview_cancel_and_compact_monochrome_render_match_disk() {
        let dir = tempfile::tempdir().unwrap();
        let items = dir.path().join("work-items");
        std::fs::create_dir_all(&items).unwrap();
        let target = Id::from_u128(0x4600_0000_0000_4000_8000_0000_0000_0099);
        let file = items.join(format!("{target}.md"));
        let source = format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {target}\npriority: normal\n---\n\n# Compact target\n"
        );
        std::fs::write(&file, &source).unwrap();

        let mut vault = Workspace::load(dir.path(), chrono_tz::UTC).unwrap();
        let paths = WorkspacePaths::from_home(dir.path().join("home"));
        let mut state = State::new(chrono::NaiveDate::from_ymd_opt(2026, 11, 24).unwrap());
        let request = super::super::work_query::Request::search("Compact target").unwrap();
        let Workspace::Local(snapshot) = &vault else {
            unreachable!();
        };
        let query = ValidatedQuery::search("Compact target").unwrap();
        let page = query_work_items(
            snapshot,
            &query,
            QueryContext::new(chrono_tz::UTC, chrono::Utc::now()).unwrap(),
        )
        .unwrap()
        .into_result()
        .unwrap();
        let page_bytes = serde_json::to_vec(&page).unwrap();
        let mut panel = super::super::work_query::Panel::new(request);
        panel.page = Some(Ok(page));
        panel.navigate(KeyCode::Home);
        state.overlay = super::super::Overlay::WorkQuery(panel);

        // Space marks the row.
        state.handle(
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
            &vault,
        );
        assert!(state.message.contains("1 marked"));

        // Preview through shared Application path without touching disk.
        let page: mcbtodo_client::markdown_local::work_query::QueryResult =
            serde_json::from_slice(&page_bytes).unwrap();
        let selection = Selection::from_page(
            &page,
            &[target],
            WorkItemBatchChange::Patch {
                patch: mcbtodo_domain::WorkItemPatch {
                    priority: Some(Priority::Urgent),
                    ..Default::default()
                },
            },
        )
        .unwrap();
        state.preview_work_item_batch(dir.path(), &vault, &paths, selection);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), source);

        // Render preview at 28×6 monochrome and verify confirmation footer.
        let mut terminal = Terminal::new(TestBackend::new(28, 6)).unwrap();
        let model = super::super::session::present(&state, &vault);
        let theme =
            super::super::theme::Theme::with_palette(mcbtodo_platform::TuiTheme::Monochrome);
        terminal
            .draw(|frame| super::super::render::draw(frame, &model, theme))
            .unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(rendered.contains("Enter confirm"), "{rendered}");
        assert!(rendered.contains("Esc cancel"), "{rendered}");

        // Esc cancels with no writes.
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault);
        assert_eq!(
            state.message,
            "Batch cancelled · no selected documents written"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), source);

        // Re-preview and press Enter to confirm; verify disk updated.
        let selection = Selection::from_page(
            &page,
            &[target],
            WorkItemBatchChange::Patch {
                patch: mcbtodo_domain::WorkItemPatch {
                    priority: Some(Priority::Urgent),
                    ..Default::default()
                },
            },
        )
        .unwrap();
        state.preview_work_item_batch(dir.path(), &vault, &paths, selection);
        let action = state.handle(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &vault);
        let super::super::Action::CommitWorkItemBatch(confirmation) = action else {
            panic!("expected CommitWorkItemBatch action");
        };
        state.commit_work_item_batch(dir.path(), &mut vault, &paths, confirmation);
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("priority: urgent")
        );
    }

    #[test]
    fn cross_filter_marks_keep_original_revision_show_hidden_count_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        let items = dir.path().join("work-items");
        std::fs::create_dir_all(&items).unwrap();
        let alpha = Id::from_u128(0x4600_0000_0000_4000_8000_0000_0000_00a1);
        let beta = Id::from_u128(0x4600_0000_0000_4000_8000_0000_0000_00b2);
        let alpha_file = items.join(format!("{alpha}.md"));
        let beta_file = items.join(format!("{beta}.md"));
        std::fs::write(
            &alpha_file,
            format!("---\nschema: mcbtodo.work-item/v2\nid: {alpha}\npriority: normal\n---\n\n# Alpha filter\n"),
        )
        .unwrap();
        std::fs::write(
            &beta_file,
            format!("---\nschema: mcbtodo.work-item/v2\nid: {beta}\npriority: normal\n---\n\n# Beta filter\n"),
        )
        .unwrap();

        let mut vault = Workspace::load(dir.path(), chrono_tz::UTC).unwrap();
        let paths = WorkspacePaths::from_home(dir.path().join("home"));
        let mut state = State::new(chrono::NaiveDate::from_ymd_opt(2026, 11, 24).unwrap());

        let load_search = |vault: &Workspace, term: &str| {
            let Workspace::Local(snapshot) = vault else {
                unreachable!();
            };
            query_work_items(
                snapshot,
                &ValidatedQuery::search(term).unwrap(),
                QueryContext::new(chrono_tz::UTC, chrono::Utc::now()).unwrap(),
            )
            .unwrap()
            .into_result()
            .unwrap()
        };

        // Filter A: install page and mark alpha.
        let page_a = load_search(&vault, "Alpha filter");
        let orig_alpha_rev = page_a.groups[0].rows[0].revision.clone();
        let mut panel_a = super::super::work_query::Panel::new(
            super::super::work_query::Request::search("Alpha filter").unwrap(),
        );
        panel_a.page = Some(Ok(page_a));
        panel_a.navigate(KeyCode::Home);
        state.overlay = super::super::Overlay::WorkQuery(panel_a);
        state.handle(
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
            &vault,
        );
        assert!(state.message.contains("1 marked"));

        // Switch to disjoint Filter B in the same query workspace.
        state.open_work_query(super::super::work_query::Request::search("Beta filter").unwrap());
        let page_b = load_search(&vault, "Beta filter");
        if let super::super::Overlay::WorkQuery(panel) = &mut state.overlay {
            panel.page = Some(Ok(page_b));
            panel.navigate(KeyCode::Home);
            assert_eq!(panel.marked_count(), 1);
            assert_eq!(panel.hidden_marks_count(), 1);
        }

        // Render at 28×6 monochrome: hidden count and clear shortcut are visible.
        let mut terminal = Terminal::new(TestBackend::new(28, 6)).unwrap();
        let model = super::super::session::present(&state, &vault);
        let theme =
            super::super::theme::Theme::with_palette(mcbtodo_platform::TuiTheme::Monochrome);
        terminal
            .draw(|frame| super::super::render::draw(frame, &model, theme))
            .unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(rendered.contains("1 marked (1 hidden)"), "{rendered}");
        assert!(rendered.contains("c clear"), "{rendered}");

        // Mark beta on Filter B.
        state.handle(
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
            &vault,
        );
        assert!(
            state.message.contains("2 marked (1 hidden)"),
            "{}",
            state.message
        );

        // Externally modify hidden alpha and reload Vault; hidden mark MUST retain original revision.
        LocalMarkdown::new(dir.path(), chrono_tz::UTC)
            .commands()
            .patch_work_item(
                alpha,
                &orig_alpha_rev,
                mcbtodo_domain::WorkItemPatch {
                    tags: Some(vec!["external".into()]),
                    ..Default::default()
                },
                false,
            )
            .unwrap();
        state.reload(dir.path(), &mut vault);
        let beta_before = std::fs::read_to_string(&beta_file).unwrap();
        let alpha_after_ext = std::fs::read_to_string(&alpha_file).unwrap();

        let selection = match &state.overlay {
            super::super::Overlay::WorkQuery(panel) => panel
                .batch_selection(WorkItemBatchChange::Patch {
                    patch: mcbtodo_domain::WorkItemPatch {
                        priority: Some(Priority::High),
                        ..Default::default()
                    },
                })
                .unwrap(),
            _ => unreachable!(),
        };
        state.preview_work_item_batch(dir.path(), &vault, &paths, selection);
        if let super::super::Overlay::WorkQuery(panel) = &state.overlay {
            let review = panel.batch.as_ref().expect("preview open");
            assert!(!review.can_confirm());
            assert!(review.text.contains(&alpha.to_string()));
            assert!(review.text.contains(&beta.to_string()));
            assert!(
                review
                    .text
                    .contains(&format!("Displayed revision {orig_alpha_rev}"))
            );
            assert!(review.text.contains("Current revision "));
        }
        assert_eq!(
            std::fs::read_to_string(&alpha_file).unwrap(),
            alpha_after_ext
        );
        assert_eq!(std::fs::read_to_string(&beta_file).unwrap(), beta_before);

        // Dismiss preview and press 'c' to clear both visible and hidden marks.
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault);
        state.handle(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            &vault,
        );
        assert_eq!(state.message, "Cleared 2 marked WorkItems");
        if let super::super::Overlay::WorkQuery(panel) = &state.overlay {
            assert_eq!(panel.marked_count(), 0);
            assert_eq!(panel.hidden_marks_count(), 0);
        }
    }
}
