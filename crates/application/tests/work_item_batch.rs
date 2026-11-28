use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use mcbtodo_application::{
    VaultCommands, VaultQueries,
    work_item_batch::{
        BatchCommit, BatchDisposition, MAX_TARGETS, MarkedTarget, Preview, Selection,
    },
    work_query::{QueryContext, QueryResult, ValidatedQuery},
};
use mcbtodo_domain::{
    Id, Priority, WorkItemBatchChange, WorkItemDestination, WorkItemFieldEdit, WorkItemPatch,
    WorkItemPlan, WorkItemStatus,
};
use mcbtodo_vault::Vault;

const AT: &str = "2026-11-24T15:30:00Z";
const PROJECT: &str = "46000000-0000-4000-8000-000000000064";
const TASK_SHARED: &str = "46000000-0000-4000-8000-000000000001";
const UNIT_BLOCKED: &str = "46000000-0000-4000-8000-000000000002";
const DONE: &str = "46000000-0000-4000-8000-000000000004";
const ARCHIVED_TASK: &str = "46000000-0000-4000-8000-000000000006";
const PLAN: &str = "46000000-0000-4000-8000-000000000007";
const IN_PROGRESS: &str = "46000000-0000-4000-8000-000000000008";
const NATIVE_SHARED: &str = "46000000-0000-4000-8000-000000000009";
const DEEP_CHILD: &str = "46000000-0000-4000-8000-00000000000b";
const CANCELLED_13: &str = "46000000-0000-4000-8000-00000000000d";
const CANCELLED_16: &str = "46000000-0000-4000-8000-000000000010";

fn id(text: &str) -> Id {
    text.parse().unwrap()
}

fn fixture_copy() -> tempfile::TempDir {
    let source = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/workitem-query/vault"
    ));
    let dest = tempfile::tempdir().unwrap();
    copy_dir(source, dest.path());
    dest
}

fn copy_dir(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let target = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn markdown_snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                walk(&path, root, out);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                out.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(&path).unwrap(),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn query_all(root: &Path) -> QueryResult {
    let query = ValidatedQuery::from_json(r#"{"version":1,"limit":50}"#).unwrap();
    let cx = QueryContext::new(chrono_tz::UTC, AT.parse::<DateTime<Utc>>().unwrap()).unwrap();
    VaultQueries::new(root, chrono_tz::UTC)
        .query_work_items(&query, cx)
        .unwrap()
        .into_result()
        .unwrap()
}

fn query_search(root: &Path, text: &str) -> QueryResult {
    let query = ValidatedQuery::search(text).unwrap();
    let cx = QueryContext::new(chrono_tz::UTC, AT.parse::<DateTime<Utc>>().unwrap()).unwrap();
    VaultQueries::new(root, chrono_tz::UTC)
        .query_work_items(&query, cx)
        .unwrap()
        .into_result()
        .unwrap()
}

fn commands(root: &Path) -> VaultCommands {
    VaultCommands::new(root, chrono_tz::UTC)
}

fn clone_page(page: &QueryResult) -> QueryResult {
    serde_json::from_slice(&serde_json::to_vec(page).unwrap()).unwrap()
}

fn patch_priority(priority: Priority) -> WorkItemBatchChange {
    WorkItemBatchChange::Patch {
        patch: WorkItemPatch {
            priority: Some(priority),
            ..Default::default()
        },
    }
}

#[test]
fn selection_binds_single_query_page_display_order_and_rejects_bad_inputs() {
    let vault = fixture_copy();
    let page = query_search(vault.path(), "Shared title");
    let all = query_all(vault.path());

    // Empty and duplicate selections are rejected.
    assert!(Selection::from_page(&page, &[], patch_priority(Priority::High)).is_err());
    assert!(
        Selection::from_page(
            &page,
            &[id(TASK_SHARED), id(TASK_SHARED)],
            patch_priority(Priority::High),
        )
        .is_err()
    );

    // A UUID present in the Vault but absent from the displayed query page is rejected.
    let err = Selection::from_page(&page, &[id(DONE)], patch_priority(Priority::High))
        .unwrap_err()
        .to_string();
    assert!(err.contains(DONE), "{err}");

    // Display order from the query page wins over argument order.
    let selection = Selection::from_page(
        &page,
        &[id(NATIVE_SHARED), id(TASK_SHARED)],
        patch_priority(Priority::High),
    )
    .unwrap();
    let ordered: Vec<_> = selection.ids().collect();
    assert_eq!(ordered, vec![id(TASK_SHARED), id(NATIVE_SHARED)]);

    // Oversized selection (> MAX_TARGETS) is rejected.
    let mut big_page = clone_page(&all);
    let base_row = serde_json::to_value(&big_page.groups[0].rows[0]).unwrap();
    let mut many_ids = Vec::new();
    big_page.groups[0].rows.clear();
    for i in 1..=(MAX_TARGETS as u128 + 1) {
        let mut row: mcbtodo_application::work_query::QueryRow =
            serde_json::from_value(base_row.clone()).unwrap();
        row.id = Id::from_u128(0x9000 + i);
        many_ids.push(row.id);
        big_page.groups[0].rows.push(row);
    }
    assert!(Selection::from_page(&big_page, &many_ids, patch_priority(Priority::High)).is_err());

    // Oversized change (> 4 KiB) is rejected.
    let huge_change = WorkItemBatchChange::Patch {
        patch: WorkItemPatch {
            tags: Some(vec!["x".repeat(5000)]),
            ..Default::default()
        },
    };
    assert!(Selection::from_page(&page, &[id(NATIVE_SHARED)], huge_change).is_err());

    // Tampered displayed revision or inherited project on the page fails preview with no writes.
    let before = markdown_snapshot(vault.path());
    let mut tampered = clone_page(&page);
    tampered.groups[0].rows[1].revision = "0".repeat(64);
    let selection = Selection::from_page(
        &tampered,
        &[id(NATIVE_SHARED)],
        patch_priority(Priority::High),
    )
    .unwrap();
    let preview = commands(vault.path())
        .review_work_item_batch(selection)
        .unwrap();
    assert!(preview.review.approval.is_none());
    assert!(preview.review.rows[0].error.is_some());
    assert!(preview.confirm().is_err());
    assert_eq!(markdown_snapshot(vault.path()), before);
}

#[test]
fn batch_patch_and_status_reuse_phase_one_lifecycle_and_preserve_v1() {
    let vault = fixture_copy();
    let root = vault.path();

    // Add Evidence, workflow_revision, depends_on, and Markdown body to DONE and CANCELLED_16.
    let workflow_hash = "a".repeat(64);
    let done_path = root.join(format!("work-items/{DONE}.md"));
    let done_orig = fs::read_to_string(&done_path).unwrap().replace(
        "status: completed\n",
        &format!(
            "status: completed\nworkflow_revision: {workflow_hash}\nevidence: [{{run_id: 70000000-0000-4000-8000-000000000001, step_index: 3}}]\ndepends_on: [{NATIVE_SHARED}]\n"
        ),
    );
    let done_orig = format!("{done_orig}\nRetained recovery body.\n");
    fs::write(&done_path, &done_orig).unwrap();

    let cancelled_path = root.join(format!("work-items/{CANCELLED_16}.md"));
    let cancelled_orig = fs::read_to_string(&cancelled_path).unwrap().replace(
        "status: cancelled\n",
        "status: cancelled\nevidence: [{run_id: 70000000-0000-4000-8000-000000000002, step_index: 7}]\n",
    );
    let cancelled_orig = format!("{cancelled_orig}\nCancelled notes.\n");
    fs::write(&cancelled_path, &cancelled_orig).unwrap();

    // Create a native archived item and a native dependent item for lifecycle checks.
    let archived_native = Id::from_u128(0x4600_0000_0000_4000_8000_0000_0000_00f1);
    fs::write(
        root.join(format!("work-items/{archived_native}.md")),
        format!("---\nschema: mcbtodo.work-item/v2\nid: {archived_native}\nstatus: archived\n---\n\n# Archived native\n"),
    )
    .unwrap();
    let dependent = Id::from_u128(0x4600_0000_0000_4000_8000_0000_0000_00f2);
    fs::write(
        root.join(format!("work-items/{dependent}.md")),
        format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {dependent}\nstatus: todo\ndepends_on: [{NATIVE_SHARED}]\n---\n\n# Dependent native\n"
        ),
    )
    .unwrap();

    // 1) Mixed batch with unsupported field on v1 rejects entire preview with 0 writes.
    let before = markdown_snapshot(root);
    let page = query_all(root);
    let bad_plan = WorkItemBatchChange::Patch {
        patch: WorkItemPatch {
            plan: Some(WorkItemFieldEdit::Set {
                value: WorkItemPlan {
                    start: "2026-11-25T09:00:00Z".parse().unwrap(),
                    end: "2026-11-25T10:00:00Z".parse().unwrap(),
                },
            }),
            ..Default::default()
        },
    };
    let preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(
                &page,
                &[id(TASK_SHARED), id(UNIT_BLOCKED), id(NATIVE_SHARED)],
                bad_plan,
            )
            .unwrap(),
        )
        .unwrap();
    assert!(preview.review.approval.is_none());
    assert!(
        preview.review.rows[0]
            .error
            .as_deref()
            .unwrap()
            .contains("planned time")
    );
    assert!(
        preview.review.rows[1]
            .error
            .as_deref()
            .unwrap()
            .contains("planned time")
    );
    assert!(preview.review.rows[2].error.is_none());
    assert_eq!(markdown_snapshot(root), before);

    // 2) Mixed batch with supported property succeeds across v1 Task, v1 WorkUnit, and v2 WorkItem.
    let preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(
                &page,
                &[id(TASK_SHARED), id(UNIT_BLOCKED), id(NATIVE_SHARED)],
                patch_priority(Priority::Urgent),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(preview.review.approval.is_some());
    assert_eq!(markdown_snapshot(root), before);
    let receipt = commands(root)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    assert!(receipt.succeeded());
    assert!(
        fs::read_to_string(root.join("projects/inquiry/tasks/a.md"))
            .unwrap()
            .contains("mcbtodo.task/v1")
    );
    assert!(
        fs::read_to_string(root.join("projects/inquiry/units/b.md"))
            .unwrap()
            .contains("mcbtodo.work-unit/v1")
    );

    // 3) Archived v1 Task and archived v2 WorkItem reject mutating patch and status transitions.
    let page = query_all(root);
    let before = markdown_snapshot(root);
    for change in [
        patch_priority(Priority::High),
        WorkItemBatchChange::Status {
            status: WorkItemStatus::Todo,
        },
    ] {
        let preview = commands(root)
            .review_work_item_batch(
                Selection::from_page(&page, &[id(ARCHIVED_TASK), archived_native], change).unwrap(),
            )
            .unwrap();
        assert!(preview.review.approval.is_none());
        assert!(preview.review.rows.iter().all(|row| row.error.is_some()));
    }
    assert_eq!(markdown_snapshot(root), before);

    // 4) Dependency completion order: blocked dependent alone or reversed order fails;
    //    ordered [prereq, dependent] succeeds in one batch.
    let complete = WorkItemBatchChange::Status {
        status: WorkItemStatus::Completed,
    };
    let blocked_preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(&page, &[dependent], complete.clone()).unwrap(),
        )
        .unwrap();
    assert!(blocked_preview.review.approval.is_none());
    assert!(
        blocked_preview.review.rows[0]
            .error
            .as_deref()
            .unwrap()
            .contains("blocked")
    );

    // Build a reversed page order where dependent precedes NATIVE_SHARED.
    let mut reversed_page = clone_page(&page);
    reversed_page.groups[0].rows.reverse();
    let rev_preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(
                &reversed_page,
                &[dependent, id(NATIVE_SHARED)],
                complete.clone(),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(rev_preview.review.approval.is_none());
    assert!(rev_preview.review.rows[0].error.is_some());

    // Normal UUID ascending order puts NATIVE_SHARED before dependent -> both succeed!
    let ordered_preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(&page, &[id(NATIVE_SHARED), dependent], complete).unwrap(),
        )
        .unwrap();
    assert!(ordered_preview.review.approval.is_some());
    let receipt = commands(root)
        .commit_work_item_batch(ordered_preview.confirm().unwrap(), false)
        .unwrap();
    assert!(receipt.succeeded());

    // 5) Recovery (reopen completed & undo cancel) preserves UUID, depends_on, parent_id,
    //    workflow_revision, evidence, and Markdown body byte-for-byte.
    let page = query_all(root);
    let restore = WorkItemBatchChange::Status {
        status: WorkItemStatus::Todo,
    };
    let preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(&page, &[id(DONE), id(CANCELLED_16)], restore).unwrap(),
        )
        .unwrap();
    assert!(preview.review.approval.is_some());
    let receipt = commands(root)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    assert!(receipt.succeeded());
    assert_eq!(
        fs::read_to_string(&done_path)
            .unwrap()
            .split_inclusive('\n')
            .filter(|line| !line.starts_with("# mcbtodo completion-history/v1 "))
            .collect::<String>(),
        done_orig.replace("status: completed", "status: todo")
    );
    assert_eq!(
        fs::read_to_string(&cancelled_path).unwrap(),
        cancelled_orig.replace("status: cancelled", "status: todo")
    );
    let loaded = Vault::load(root, chrono_tz::UTC).unwrap();
    use mcbtodo_domain::WorkItemCompletionKind::Reopened;
    let history = loaded.work_item_history(id(DONE)).unwrap().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].kind, Reopened);
    assert!(
        loaded
            .work_item_history(id(CANCELLED_16))
            .unwrap()
            .unwrap()
            .is_empty()
    );
    assert_eq!(loaded.work_item(id(DONE)).unwrap().data.evidence.len(), 1);
    assert_eq!(
        loaded.work_item(id(DONE)).unwrap().data.depends_on,
        vec![id(NATIVE_SHARED)]
    );
    assert_eq!(
        loaded.work_item(id(CANCELLED_16)).unwrap().data.parent_id,
        Some(id("46000000-0000-4000-8000-00000000000f"))
    );

    // 6) v1 Task / WorkUnit status change is rejected cleanly.
    let page = query_all(root);
    let v1_status = commands(root)
        .review_work_item_batch(
            Selection::from_page(
                &page,
                &[id(TASK_SHARED), id(UNIT_BLOCKED)],
                WorkItemBatchChange::Status {
                    status: WorkItemStatus::Todo,
                },
            )
            .unwrap(),
        )
        .unwrap();
    assert!(v1_status.review.approval.is_none());
    assert!(v1_status.review.rows.iter().all(|row| row.error.is_some()));
}

#[test]
fn batch_move_protects_hierarchy_ownership_cycles_and_descendants() {
    let vault = fixture_copy();
    let root = vault.path();
    let page = query_all(root);
    let before = markdown_snapshot(root);

    // Self-parent, cycle, non-Project UUID as Project, Project UUID as Parent, v1 Task move.
    let cases = [
        (
            id(CANCELLED_16),
            WorkItemDestination::Parent {
                id: id(CANCELLED_16),
            },
            "cannot parent itself",
        ),
        (
            id(CANCELLED_16),
            WorkItemDestination::Parent { id: id(DEEP_CHILD) },
            "cycle",
        ),
        (
            id(CANCELLED_16),
            WorkItemDestination::Project {
                id: id(NATIVE_SHARED),
            },
            "project",
        ),
        (
            id(CANCELLED_16),
            WorkItemDestination::Parent { id: id(PROJECT) },
            "missing WorkItem parent",
        ),
        (
            id(TASK_SHARED),
            WorkItemDestination::Independent,
            "native WorkItem",
        ),
    ];
    for (target, destination, needle) in cases {
        let preview = commands(root)
            .review_work_item_batch(
                Selection::from_page(&page, &[target], WorkItemBatchChange::Move { destination })
                    .unwrap(),
            )
            .unwrap();
        assert!(preview.review.approval.is_none(), "accepted {needle}");
        let err = preview.review.rows[0].error.as_deref().unwrap();
        assert!(err.contains(needle), "expected {needle} in {err}");
    }
    assert_eq!(markdown_snapshot(root), before);

    // A descendant with an explicit project_id blocks moving its ancestor to a different Project.
    let pinned_child = Id::from_u128(0x4600_0000_0000_4000_8000_0000_0000_00f3);
    fs::write(
        root.join(format!("work-items/{pinned_child}.md")),
        format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {pinned_child}\nparent_id: {CANCELLED_13}\nproject_id: {PROJECT}\n---\n\n# Pinned child\n"
        ),
    )
    .unwrap();
    let page = query_all(root);
    let before = markdown_snapshot(root);
    let mismatch = commands(root)
        .review_work_item_batch(
            Selection::from_page(
                &page,
                &[id(CANCELLED_13)],
                WorkItemBatchChange::Move {
                    destination: WorkItemDestination::Independent,
                },
            )
            .unwrap(),
        )
        .unwrap();
    assert!(mismatch.review.approval.is_none());
    assert!(
        mismatch.review.rows[0]
            .error
            .as_deref()
            .unwrap()
            .contains("differs from the effective project")
    );
    assert_eq!(markdown_snapshot(root), before);

    // Moving CANCELLED_16 to Independent updates DEEP_CHILD's inherited Project without editing DEEP_CHILD.
    let child_bytes = fs::read(root.join(format!("work-items/{DEEP_CHILD}.md"))).unwrap();
    let preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(
                &page,
                &[id(CANCELLED_16)],
                WorkItemBatchChange::Move {
                    destination: WorkItemDestination::Independent,
                },
            )
            .unwrap(),
        )
        .unwrap();
    assert!(preview.review.approval.is_some());
    assert_eq!(preview.review.rows[0].descendants_affected, 1);

    // Adding a new descendant between preview and confirm rejects the move with 0 writes.
    let new_descendant = Id::from_u128(0x4600_0000_0000_4000_8000_0000_0000_00f4);
    fs::write(
        root.join(format!("work-items/{new_descendant}.md")),
        format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {new_descendant}\nparent_id: {CANCELLED_16}\n---\n\n# Concurrent child\n"
        ),
    )
    .unwrap();
    let snapshot_with_child = markdown_snapshot(root);
    let rejected = commands(root)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    assert!(matches!(rejected, BatchCommit::Rejected { .. }));
    assert_eq!(markdown_snapshot(root), snapshot_with_child);

    // Fresh query sees both descendants (DEEP_CHILD and new_descendant) and succeeds.
    let fresh = query_all(root);
    let preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(
                &fresh,
                &[id(CANCELLED_16)],
                WorkItemBatchChange::Move {
                    destination: WorkItemDestination::Independent,
                },
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(preview.review.rows[0].descendants_affected, 2);
    let receipt = commands(root)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    assert!(receipt.succeeded());
    assert_eq!(
        fs::read(root.join(format!("work-items/{DEEP_CHILD}.md"))).unwrap(),
        child_bytes
    );
    let loaded = Vault::load(root, chrono_tz::UTC).unwrap();
    assert_eq!(
        loaded.work_item_row(id(DEEP_CHILD)).unwrap().project_id,
        None
    );

    // Moving PLAN under a v1 Task parent inherits that Task's Project.
    let fresh = query_all(root);
    let preview = commands(root)
        .review_work_item_batch(
            Selection::from_page(
                &fresh,
                &[id(PLAN)],
                WorkItemBatchChange::Move {
                    destination: WorkItemDestination::Parent {
                        id: id(TASK_SHARED),
                    },
                },
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(
        preview.review.rows[0].after.as_ref().unwrap().project_id,
        Some(id(PROJECT))
    );
    let receipt = commands(root)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    assert!(receipt.succeeded());
    let loaded = Vault::load(root, chrono_tz::UTC).unwrap();
    assert_eq!(
        loaded.work_item_row(id(PLAN)).unwrap().project_id,
        Some(id(PROJECT))
    );
}

#[test]
fn conflict_identity_guard_cross_vault_and_retry_match_disk_state() {
    let vault_a = fixture_copy();
    let vault_b = fixture_copy();
    let root_a = vault_a.path();
    let root_b = vault_b.path();

    // 1) Cross-vault approval replay is rejected with 0 writes.
    let page_a = query_search(root_a, "Shared title");
    let preview_a = commands(root_a)
        .review_work_item_batch(
            Selection::from_page(
                &page_a,
                &[id(TASK_SHARED), id(NATIVE_SHARED)],
                patch_priority(Priority::High),
            )
            .unwrap(),
        )
        .unwrap();
    let before_b = markdown_snapshot(root_b);
    let confirmation_a = preview_a.confirm().unwrap();
    let cross = commands(root_b)
        .commit_work_item_batch(confirmation_a, false)
        .unwrap();
    assert!(matches!(cross, BatchCommit::Rejected { .. }));
    assert_eq!(markdown_snapshot(root_b), before_b);

    // 2) Tampered preview JSON is rejected with 0 writes.
    let preview_a = commands(root_a)
        .review_work_item_batch(
            Selection::from_page(
                &page_a,
                &[id(TASK_SHARED), id(NATIVE_SHARED)],
                patch_priority(Priority::High),
            )
            .unwrap(),
        )
        .unwrap();
    let mut tampered_json = serde_json::to_value(&preview_a).unwrap();
    tampered_json["review"]["rows"][0]["title"] = serde_json::json!("Tampered");
    let tampered_preview: Preview = serde_json::from_value(tampered_json).unwrap();
    let before_a = markdown_snapshot(root_a);
    let rejected = commands(root_a)
        .commit_work_item_batch(tampered_preview.confirm().unwrap(), false)
        .unwrap();
    assert!(matches!(rejected, BatchCommit::Rejected { .. }));
    assert_eq!(markdown_snapshot(root_a), before_a);

    // 3) Prerequisite guard change between preview and confirm rejects completion with 0 writes.
    let dep = Id::from_u128(0x4600_0000_0000_4000_8000_0000_0000_00f5);
    fs::write(
        root_a.join(format!("work-items/{dep}.md")),
        format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {dep}\nstatus: todo\ndepends_on: [{DONE}]\n---\n\n# Guarded dependent\n"
        ),
    )
    .unwrap();
    let page = query_all(root_a);
    let preview = commands(root_a)
        .review_work_item_batch(
            Selection::from_page(
                &page,
                &[dep],
                WorkItemBatchChange::Status {
                    status: WorkItemStatus::Completed,
                },
            )
            .unwrap(),
        )
        .unwrap();
    assert!(preview.review.approval.is_some());
    // Reopen DONE outside the batch before confirming.
    let done_rev = Vault::load(root_a, chrono_tz::UTC)
        .unwrap()
        .revision(id(DONE))
        .unwrap()
        .digest();
    commands(root_a)
        .set_work_item_status(id(DONE), &done_rev, WorkItemStatus::Todo, false)
        .unwrap();
    let after_reopen = markdown_snapshot(root_a);
    let rejected = commands(root_a)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    assert!(matches!(rejected, BatchCommit::Rejected { .. }));
    assert_eq!(markdown_snapshot(root_a), after_reopen);

    // 4) Identity conflict: target UUID replaced by a Project document on disk between query and confirm.
    let page = query_all(root_a);
    let preview = commands(root_a)
        .review_work_item_batch(
            Selection::from_page(&page, &[id(IN_PROGRESS)], patch_priority(Priority::High))
                .unwrap(),
        )
        .unwrap();
    fs::remove_file(root_a.join(format!("work-items/{IN_PROGRESS}.md"))).unwrap();
    let conflict_dir = root_a.join("projects/conflict");
    fs::create_dir_all(&conflict_dir).unwrap();
    fs::write(
        conflict_dir.join("project.md"),
        format!(
            "---\nschema: mcbtodo.project/v1\nid: {IN_PROGRESS}\n---\n\n# Replaced as Project\n"
        ),
    )
    .unwrap();
    let conflict_snapshot = markdown_snapshot(root_a);
    let rejected = commands(root_a)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    match rejected {
        BatchCommit::Rejected { reason, review } => {
            assert!(reason.contains("no selected documents written"), "{reason}");
            assert!(review.rows[0].error.is_some());
        }
        other => panic!("expected rejected commit on identity conflict, got {other:?}"),
    }
    assert_eq!(markdown_snapshot(root_a), conflict_snapshot);

    // 5) Unchanged + Published mixed batch succeeds and leaves unchanged bytes identical.
    let page = query_search(root_b, "Shared title");
    let task_before = fs::read(root_b.join("projects/inquiry/tasks/a.md")).unwrap();
    let preview = commands(root_b)
        .review_work_item_batch(
            Selection::from_page(
                &page,
                &[id(TASK_SHARED), id(NATIVE_SHARED)],
                patch_priority(Priority::Normal),
            )
            .unwrap(),
        )
        .unwrap();
    let receipt = commands(root_b)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    assert!(receipt.succeeded());
    match receipt {
        BatchCommit::Finished { outcomes } => {
            assert!(matches!(outcomes[0].1, BatchDisposition::Unchanged { .. }));
            assert!(matches!(outcomes[1].1, BatchDisposition::Unchanged { .. }));
        }
        other => panic!("expected finished unchanged batch, got {other:?}"),
    }
    assert_eq!(
        fs::read(root_b.join("projects/inquiry/tasks/a.md")).unwrap(),
        task_before
    );
}

#[test]
fn cross_filter_selection_keeps_observed_revisions_rejects_conflicts_and_publishes() {
    const PAST_DATE: &str = "46000000-0000-4000-8000-00000000000a";
    const ACROSS_MIDNIGHT: &str = "46000000-0000-4000-8000-00000000000c";

    let vault = fixture_copy();
    let root = vault.path();
    let page_a = query_search(root, "Past date");
    let page_b = query_search(root, "Across midnight");
    assert_eq!(page_a.groups[0].rows.len(), 1);
    assert_eq!(page_b.groups[0].rows.len(), 1);

    let id_a = id(PAST_DATE);
    let id_b = id(ACROSS_MIDNIGHT);
    let rev_a = page_a.groups[0].rows[0].revision.clone();
    let rev_b = page_b.groups[0].rows[0].revision.clone();

    // Cross-filter selection from two disjoint pages lists both UUIDs, original revisions, and diffs.
    let mark_a = MarkedTarget::from_page(&page_a, id_a).unwrap();
    let mark_b = MarkedTarget::from_page(&page_b, id_b).unwrap();
    let from_marked =
        Selection::from_marked(&[mark_a, mark_b], patch_priority(Priority::High)).unwrap();
    let from_pages = Selection::from_pages(
        &[&page_a, &page_b],
        &[id_a, id_b],
        patch_priority(Priority::High),
    )
    .unwrap();
    assert_eq!(from_marked, from_pages);

    let before = markdown_snapshot(root);
    let preview = commands(root).review_work_item_batch(from_pages).unwrap();
    assert!(preview.review.approval.is_some());
    assert_eq!(preview.review.rows.len(), 2);
    assert_eq!(preview.review.rows[0].id, id_a);
    assert_eq!(preview.review.rows[0].displayed_revision, rev_a);
    assert_eq!(preview.review.rows[1].id, id_b);
    assert_eq!(preview.review.rows[1].displayed_revision, rev_b);
    assert_eq!(markdown_snapshot(root), before);

    // Conflicting revisions for the same UUID across two pages are rejected rather than swapped.
    let mut conflicting_a = clone_page(&page_a);
    conflicting_a.groups[0].rows[0].revision = "0".repeat(64);
    let conflict_err = Selection::from_pages(
        &[&page_a, &conflicting_a],
        &[id_a],
        patch_priority(Priority::High),
    )
    .unwrap_err()
    .to_string();
    assert!(
        conflict_err.contains("conflicting revisions"),
        "{conflict_err}"
    );

    // Exceeding MAX_TARGETS query pages is rejected.
    let too_many: Vec<&QueryResult> = std::iter::repeat_n(&page_a, MAX_TARGETS + 1).collect();
    assert!(Selection::from_pages(&too_many, &[id_a], patch_priority(Priority::High)).is_err());

    // External edit to hidden target A after preview rejects the entire confirmation with zero writes.
    commands(root)
        .patch_work_item(
            id_a,
            &rev_a,
            WorkItemPatch {
                tags: Some(vec!["external-hidden".into()]),
                ..Default::default()
            },
            false,
        )
        .unwrap();
    let after_external = markdown_snapshot(root);
    let rejected = commands(root)
        .commit_work_item_batch(preview.confirm().unwrap(), false)
        .unwrap();
    match rejected {
        BatchCommit::Rejected { reason, review } => {
            assert!(reason.contains("no selected documents written"), "{reason}");
            assert_eq!(review.rows[0].id, id_a);
            assert_eq!(review.rows[0].displayed_revision, rev_a);
            assert_ne!(
                review.rows[0].current_revision.as_deref(),
                Some(rev_a.as_str())
            );
            assert!(review.rows[0].error.is_some());
        }
        other => panic!("expected rejected commit when hidden target changed, got {other:?}"),
    }
    assert_eq!(markdown_snapshot(root), after_external);

    // Re-querying both filters and confirming publishes both disjoint targets.
    let fresh_a = query_search(root, "Past date");
    let fresh_b = query_search(root, "Across midnight");
    let fresh_selection = Selection::from_pages(
        &[&fresh_a, &fresh_b],
        &[id_a, id_b],
        patch_priority(Priority::High),
    )
    .unwrap();
    let fresh_preview = commands(root)
        .review_work_item_batch(fresh_selection)
        .unwrap();
    let receipt = commands(root)
        .commit_work_item_batch(fresh_preview.confirm().unwrap(), false)
        .unwrap();
    assert!(receipt.succeeded());
    let loaded = Vault::load(root, chrono_tz::UTC).unwrap();
    assert_eq!(
        loaded.work_item(id_a).unwrap().data.priority,
        Priority::High
    );
    assert_eq!(
        loaded.work_item(id_a).unwrap().data.tags,
        vec!["external-hidden"]
    );
    assert_eq!(
        loaded.work_item(id_b).unwrap().data.priority,
        Priority::High
    );
}
