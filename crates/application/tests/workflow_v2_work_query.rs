use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use mcbtodo_application::{
    VaultQueries,
    work_query::{self, QueryContext, QueryRow, ValidatedQuery},
    workflow_v2::{
        V2ReadContext, WorkQueryV1Input, execute_v2_read_action, execute_work_query_v1,
        execute_work_query_v1_from_vault_path, vault_work_item_fingerprint,
    },
};
use mcbtodo_domain::{WorkItemReadiness, WorkItemSource, time::Deadline};
use mcbtodo_vault::Vault;
use mcbtodo_workflow::v2::{
    CompareOp, CompileOptions, EvalEnv, Expr, ExprBudget, SchemaId, SchemaRegistry, Type, TypeEnv,
    V2ActionCapability, V2ActionError, V2ActionRegistry, Value, ValueBudget,
    action::work_query_v1_descriptor, compile_expr, decode_canonical, evaluate_expr,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const AS_OF_STR: &str = "2026-11-24T15:30:00Z";
const PROJ_A: &str = "51000000-0000-4000-8000-000000000001";
const PROJ_B: &str = "51000000-0000-4000-8000-000000000002";
const MISSING_PROJ: &str = "51000000-0000-4000-8000-ffffffffffff";

// Overdue items deliberately share deadlines/priorities to exercise UUID tie-breaking.
const ITEM_BLOCKED: &str = "52000000-0000-4000-8000-000000000002";
const ITEM_PREREQ: &str = "52000000-0000-4000-8000-000000000009";
const ITEM_TIE_HIGH_UUID: &str = "52000000-0000-4000-8000-00000000000b";
const ITEM_TIE_LOW_UUID: &str = "52000000-0000-4000-8000-000000000005";
const ITEM_TIMED_OVERDUE: &str = "52000000-0000-4000-8000-000000000008";
const ITEM_OTHER_PROJECT: &str = "52000000-0000-4000-8000-00000000000c";
const ITEM_CHILD_INHERIT: &str = "52000000-0000-4000-8000-00000000000d";
const LEGACY_TASK_OVERDUE: &str = "52000000-0000-4000-8000-00000000000e";

fn as_of() -> DateTime<Utc> {
    AS_OF_STR.parse().unwrap()
}

fn uuid(raw: &str) -> Uuid {
    raw.parse().unwrap()
}

fn write_file(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

/// Builds a deterministic, isolated synthetic Vault in a temporary directory.
fn build_synthetic_vault(root: &Path) {
    write_file(
        root,
        "projects/alpha/project.md",
        &format!(
            r#"---
schema: mcbtodo.project/v1
id: {PROJ_A}
status: active
tags: [phase5]
---
# Alpha Project
"#
        ),
    );
    write_file(
        root,
        "projects/beta/project.md",
        &format!(
            r#"---
schema: mcbtodo.project/v1
id: {PROJ_B}
status: active
tags: [other]
---
# Beta Project
"#
        ),
    );

    // Uncompleted prerequisite (future deadline, not overdue itself).
    write_file(
        root,
        &format!("work-items/{ITEM_PREREQ}.md"),
        &format!(
            r#"---
schema: mcbtodo.work-item/v2
id: {ITEM_PREREQ}
project_id: {PROJ_A}
status: todo
priority: normal
deadline:
  kind: date
  value: 2026-11-30
---
# Unfinished Prerequisite
"#
        ),
    );

    // Blocked overdue item (earliest pure date deadline: 2026-11-20).
    write_file(
        root,
        &format!("work-items/{ITEM_BLOCKED}.md"),
        &format!(
            r#"---
schema: mcbtodo.work-item/v2
id: {ITEM_BLOCKED}
project_id: {PROJ_A}
status: todo
priority: urgent
depends_on:
  - {ITEM_PREREQ}
tags: [overdue, kernel]
estimated_minutes: 60
deadline:
  kind: date
  value: 2026-11-20
---
# Blocked Overdue WorkItem

Private Markdown body must not be projected into WorkItemRow@1.
"#
        ),
    );

    // Two overdue items with identical deadline (2026-11-22) and priority (high)
    // written in reverse UUID order to prove UUID ascending tie-breaking.
    write_file(
        root,
        &format!("work-items/z-{ITEM_TIE_HIGH_UUID}.md"),
        &format!(
            r#"---
schema: mcbtodo.work-item/v2
id: {ITEM_TIE_HIGH_UUID}
project_id: {PROJ_A}
status: todo
priority: high
tags: [tie]
deadline:
  kind: date
  value: 2026-11-22
---
# Tie-break Higher UUID
"#
        ),
    );
    write_file(
        root,
        &format!("work-items/a-{ITEM_TIE_LOW_UUID}.md"),
        &format!(
            r#"---
schema: mcbtodo.work-item/v2
id: {ITEM_TIE_LOW_UUID}
project_id: {PROJ_A}
status: todo
priority: high
tags: [tie]
deadline:
  kind: date
  value: 2026-11-22
---
# Tie-break Lower UUID
"#
        ),
    );

    // Child inheriting PROJ_A from ITEM_PREREQ, with timed overdue deadline on 2026-11-24T22:00+08:00
    // (= 2026-11-24T14:00:00Z < 2026-11-24T15:30:00Z).
    write_file(
        root,
        &format!("work-items/{ITEM_CHILD_INHERIT}.md"),
        &format!(
            r#"---
schema: mcbtodo.work-item/v2
id: {ITEM_CHILD_INHERIT}
parent_id: {ITEM_PREREQ}
status: in_progress
priority: normal
estimated_minutes: 30
planned_time:
  start: 2026-11-24T20:00:00+08:00
  end: 2026-11-24T21:00:00+08:00
  timezone: Asia/Shanghai
deadline:
  kind: date_time
  value: 2026-11-24T22:00:00+08:00
  timezone: Asia/Shanghai
---
# Inherited Project Timed Overdue Child
"#
        ),
    );

    // Timed deadline on 2026-11-24T23:00:00+08:00 (= 15:00:00Z < 15:30:00Z), independent (no project).
    write_file(
        root,
        &format!("work-items/{ITEM_TIMED_OVERDUE}.md"),
        &format!(
            r#"---
schema: mcbtodo.work-item/v2
id: {ITEM_TIMED_OVERDUE}
status: todo
priority: low
deadline:
  kind: date_time
  value: 2026-11-24T23:00:00+08:00
  timezone: Asia/Shanghai
---
# Independent Timed Overdue
"#
        ),
    );

    // Overdue item in PROJ_B.
    write_file(
        root,
        &format!("work-items/{ITEM_OTHER_PROJECT}.md"),
        &format!(
            r#"---
schema: mcbtodo.work-item/v2
id: {ITEM_OTHER_PROJECT}
project_id: {PROJ_B}
status: todo
priority: normal
deadline:
  kind: date
  value: 2026-11-21
---
# Beta Project Overdue
"#
        ),
    );

    // Legacy v1 Task overdue in PROJ_A.
    write_file(
        root,
        &format!("projects/alpha/tasks/{LEGACY_TASK_OVERDUE}.md"),
        &format!(
            r#"---
schema: mcbtodo.task/v1
id: {LEGACY_TASK_OVERDUE}
project_id: {PROJ_A}
status: todo
priority: normal
tags: [legacy]
deadline:
  kind: date
  value: 2026-11-23
---
# Legacy Overdue Task
"#
        ),
    );
}

/// Computes a deterministic map of `(relative_path -> sha256_hex)` for every file under `root`.
fn snapshot_tree_digests(root: &Path) -> BTreeMap<PathBuf, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                walk(base, &path, out);
            } else {
                let rel = path.strip_prefix(base).unwrap().to_path_buf();
                let bytes = fs::read(&path).unwrap();
                let digest: String = Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                out.insert(rel, digest);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn assert_row_parity(v2_row: &Value, public_row: &QueryRow, vault: &Vault) {
    let Value::Record(rec) = v2_row else {
        panic!("expected WorkItemRow@1 record");
    };
    assert_eq!(rec.schema, SchemaId::new("WorkItemRow", 1));

    let Value::EntityRef(item_ref) = &rec.fields["item"] else {
        panic!("expected EntityRef<WorkItem>");
    };
    assert_eq!(item_ref.id, public_row.id);
    assert_eq!(
        item_ref.revision.as_deref(),
        Some(public_row.revision.as_str())
    );
    assert_eq!(
        item_ref.revision.as_deref(),
        Some(vault.revision(public_row.id).unwrap().digest().as_str()),
        "observed row revision must match authoritative Vault source revision"
    );

    assert_eq!(rec.fields["title"], Value::String(public_row.title.clone()));
    let expected_source = match public_row.source {
        WorkItemSource::Native => "native",
        WorkItemSource::LegacyTask => "legacy_task",
        WorkItemSource::LegacyWorkUnit => "legacy_work_unit",
    };
    assert_eq!(
        rec.fields["source"],
        Value::String(expected_source.to_owned())
    );
    assert_eq!(
        rec.fields["status"],
        Value::String(public_row.status.as_str().to_owned())
    );

    match &public_row.readiness {
        WorkItemReadiness::Ready => {
            assert_eq!(rec.fields["readiness"], Value::String("ready".to_owned()));
            assert_eq!(rec.fields["blocked_by"], Value::List(vec![]));
        }
        WorkItemReadiness::Blocked { prerequisite_ids } => {
            assert_eq!(rec.fields["readiness"], Value::String("blocked".to_owned()));
            let Value::List(blockers) = &rec.fields["blocked_by"] else {
                panic!("expected blocked_by list");
            };
            let actual_ids: Vec<Uuid> = blockers
                .iter()
                .map(|v| match v {
                    Value::EntityRef(e) => e.id,
                    _ => panic!("expected EntityRef"),
                })
                .collect();
            assert_eq!(actual_ids, *prerequisite_ids);
        }
        WorkItemReadiness::NotApplicable => {
            assert_eq!(
                rec.fields["readiness"],
                Value::String("not_applicable".to_owned())
            );
            assert_eq!(rec.fields["blocked_by"], Value::List(vec![]));
        }
    }

    let actual_project = match &rec.fields["effective_project"] {
        Value::Option(Some(inner)) => match inner.as_ref() {
            Value::EntityRef(e) => Some(e.id),
            _ => panic!("expected Project EntityRef"),
        },
        Value::Option(None) => None,
        _ => panic!("expected Option"),
    };
    assert_eq!(actual_project, public_row.project_id);

    let actual_parent = match &rec.fields["parent"] {
        Value::Option(Some(inner)) => match inner.as_ref() {
            Value::EntityRef(e) => Some(e.id),
            _ => panic!("expected WorkItem EntityRef"),
        },
        Value::Option(None) => None,
        _ => panic!("expected Option"),
    };
    assert_eq!(actual_parent, public_row.parent_id);

    match (&rec.fields["deadline"], public_row.deadline) {
        (Value::Option(None), None) => {}
        (Value::Option(Some(inner)), Some(Deadline::Date { value })) => {
            let Value::Record(dl) = inner.as_ref() else {
                panic!("expected Deadline@1");
            };
            assert_eq!(dl.fields["kind"], Value::String("date".to_owned()));
            assert_eq!(dl.fields["date"], Value::some(Value::Date(value)));
            assert_eq!(dl.fields["instant"], Value::none());
            assert_eq!(dl.fields["timezone"], Value::none());
        }
        (Value::Option(Some(inner)), Some(Deadline::DateTime(moment))) => {
            let Value::Record(dl) = inner.as_ref() else {
                panic!("expected Deadline@1");
            };
            assert_eq!(dl.fields["kind"], Value::String("date_time".to_owned()));
            assert_eq!(dl.fields["date"], Value::none());
            assert_eq!(
                dl.fields["instant"],
                Value::some(Value::Instant(moment.instant()))
            );
            assert_eq!(
                dl.fields["timezone"],
                Value::some(Value::String(moment.timezone().name().to_owned()))
            );
        }
        other => panic!("deadline mismatch: {other:?}"),
    }
}

#[test]
fn work_query_v1_matches_public_query_covers_tie_break_partial_nomatch_and_preserves_vault() {
    let temp = tempfile::tempdir().unwrap();
    let vault_root = temp.path().join("vault");
    build_synthetic_vault(&vault_root);
    let before_digests = snapshot_tree_digests(&vault_root);

    let tz: Tz = chrono_tz::Asia::Shanghai;
    let vault = Vault::load(&vault_root, tz).unwrap();
    let schemas = SchemaRegistry::builtin();
    let budget = ValueBudget::default();
    let registry = V2ActionRegistry::builtin(&schemas);
    let descriptor = registry.resolve("work.query", 1, &schemas).unwrap();
    let ctx = V2ReadContext {
        vault: &vault,
        granted_capabilities: &[V2ActionCapability::WorkspaceRead],
        schemas: &schemas,
        budget: &budget,
        expected_vault_fingerprint: None,
    };

    // 1. Full overdue query narrowed to PROJ_A: checks blocked + ready + inherited child + legacy task + UUID tie-break.
    let overdue_alpha_inputs = WorkQueryV1Input::preset("overdue", as_of(), tz)
        .with_project_id(uuid(PROJ_A))
        .to_action_inputs();
    let exec = execute_work_query_v1(descriptor, &overdue_alpha_inputs, &ctx).unwrap();

    // Cross-check against public Phase 2 Application query on the exact same snapshot.
    let public_page = work_query::query_work_items(
        &vault,
        &exec.effective_query,
        QueryContext::new(tz, as_of()).unwrap(),
    )
    .unwrap();
    assert_eq!(exec.raw_page_json, public_page.json());
    let public_via_path = VaultQueries::new(&vault_root, tz)
        .query_work_items(
            &exec.effective_query,
            QueryContext::new(tz, as_of()).unwrap(),
        )
        .unwrap();
    assert_eq!(exec.raw_page_json, public_via_path.json());

    let public_result = public_page.into_result().unwrap();
    assert_eq!(public_result.groups.len(), 1);
    let public_rows = &public_result.groups[0].rows;

    let page_value = &exec.output.outputs["page"];
    let Value::Record(page_rec) = page_value else {
        panic!("expected QueryPage@1");
    };
    assert_eq!(page_rec.fields["has_more"], Value::Bool(false));
    assert_eq!(page_rec.fields["as_of"], Value::Instant(as_of()));
    assert_eq!(
        page_rec.fields["timezone"],
        Value::String("Asia/Shanghai".to_owned())
    );

    let Value::List(v2_rows) = &page_rec.fields["rows"] else {
        panic!("expected rows List");
    };
    assert_eq!(v2_rows.len(), 5);
    assert_eq!(v2_rows.len(), public_rows.len());

    // Exact expected order:
    // 1) 2026-11-20 blocked
    // 2) 2026-11-22 lower UUID (tie-break!)
    // 3) 2026-11-22 higher UUID (tie-break!)
    // 4) 2026-11-23 legacy task
    // 5) 2026-11-24T22:00+08:00 inherited child
    let expected_order = [
        uuid(ITEM_BLOCKED),
        uuid(ITEM_TIE_LOW_UUID),
        uuid(ITEM_TIE_HIGH_UUID),
        uuid(LEGACY_TASK_OVERDUE),
        uuid(ITEM_CHILD_INHERIT),
    ];
    let actual_order: Vec<Uuid> = v2_rows
        .iter()
        .map(|row| match row {
            Value::Record(r) => match &r.fields["item"] {
                Value::EntityRef(e) => e.id,
                _ => panic!("expected EntityRef"),
            },
            _ => panic!("expected WorkItemRow@1"),
        })
        .collect();
    assert_eq!(actual_order, expected_order);

    for (v2_row, public_row) in v2_rows.iter().zip(public_rows.iter()) {
        assert_row_parity(v2_row, public_row, &vault);
    }

    // Verify canonical codec round-trip of the real QueryPage@1 output.
    let canonical_bytes = &exec.output.canonical_bytes["page"];
    let decoded_page = decode_canonical(
        canonical_bytes,
        &Type::record("QueryPage", 1),
        &schemas,
        &budget,
    )
    .unwrap();
    assert_eq!(&decoded_page, page_value);

    // Print verifiable real output summary when run with --nocapture.
    println!(
        "EVIDENCE_OVERDUE_ALPHA_DIGEST={} BYTES={} VAULT_FINGERPRINT={} EFFECTIVE_QUERY={}",
        exec.output.output_digests["page"],
        canonical_bytes.len(),
        exec.vault_fingerprint,
        exec.effective_query.to_json().unwrap(),
    );
    println!(
        "EVIDENCE_OVERDUE_ALPHA_PUBLIC_JSON={}",
        std::str::from_utf8(&exec.raw_page_json).unwrap()
    );
    println!(
        "EVIDENCE_OVERDUE_ALPHA_V2_CANONICAL={}",
        std::str::from_utf8(canonical_bytes).unwrap()
    );

    // 2. Partial results (`has_more = true`) with bounded `limit = 2`.
    let partial_inputs = WorkQueryV1Input::preset("overdue", as_of(), tz)
        .with_project_id(uuid(PROJ_A))
        .with_limit(2)
        .to_action_inputs();
    let partial_exec = execute_work_query_v1(descriptor, &partial_inputs, &ctx).unwrap();
    let partial_public = work_query::query_work_items(
        &vault,
        &partial_exec.effective_query,
        QueryContext::new(tz, as_of()).unwrap(),
    )
    .unwrap();
    assert_eq!(partial_exec.raw_page_json, partial_public.json());
    let Value::Record(partial_rec) = &partial_exec.output.outputs["page"] else {
        panic!("expected QueryPage@1");
    };
    assert_eq!(partial_rec.fields["has_more"], Value::Bool(true));
    let Value::List(partial_rows) = &partial_rec.fields["rows"] else {
        panic!("expected List");
    };
    assert_eq!(partial_rows.len(), 2);
    assert_eq!(partial_rows[0], v2_rows[0]);
    assert_eq!(partial_rows[1], v2_rows[1]);
    println!(
        "EVIDENCE_PARTIAL_DIGEST={} ROWS={} HAS_MORE=true",
        partial_exec.output.output_digests["page"],
        partial_rows.len()
    );

    // 3. No-match query (non-existent project UUID) returns empty List, has_more = false.
    let empty_inputs = WorkQueryV1Input::preset("overdue", as_of(), tz)
        .with_project_id(uuid(MISSING_PROJ))
        .to_action_inputs();
    let empty_exec = execute_work_query_v1(descriptor, &empty_inputs, &ctx).unwrap();
    let empty_public = work_query::query_work_items(
        &vault,
        &empty_exec.effective_query,
        QueryContext::new(tz, as_of()).unwrap(),
    )
    .unwrap();
    assert_eq!(empty_exec.raw_page_json, empty_public.json());
    let empty_public_res = empty_public.into_result().unwrap();
    assert!(empty_public_res.groups.is_empty());
    let Value::Record(empty_rec) = &empty_exec.output.outputs["page"] else {
        panic!("expected QueryPage@1");
    };
    assert_eq!(empty_rec.fields["rows"], Value::List(vec![]));
    assert_eq!(empty_rec.fields["has_more"], Value::Bool(false));
    println!(
        "EVIDENCE_NOMATCH_DIGEST={} BYTES={}",
        empty_exec.output.output_digests["page"],
        empty_exec.output.canonical_bytes["page"].len()
    );

    // 4. SnapshotReplay guard & host dispatcher seam.
    let pinned_ctx = V2ReadContext {
        expected_vault_fingerprint: Some(&exec.vault_fingerprint),
        ..ctx
    };
    let replayed = execute_v2_read_action(descriptor, &overdue_alpha_inputs, &pinned_ctx).unwrap();
    assert_eq!(replayed.output_digests, exec.output.output_digests);
    assert_eq!(replayed.canonical_bytes, exec.output.canonical_bytes);

    let mismatched_ctx = V2ReadContext {
        expected_vault_fingerprint: Some(
            "0000000000000000000000000000000000000000000000000000000000000000",
        ),
        ..ctx
    };
    assert!(matches!(
        execute_v2_read_action(descriptor, &overdue_alpha_inputs, &mismatched_ctx),
        Err(V2ActionError::SnapshotMismatch { .. })
    ));

    // 5. Run pure v2 expression Map over the real returned `List<WorkItemRow@1>` -> `List<Assessment@1>`.
    let map_classify = Expr::Map {
        list: Box::new(Expr::Field {
            target: Box::new(Expr::Var("page".to_owned())),
            field: "rows".to_owned(),
        }),
        item_var: "row".to_owned(),
        body: Box::new(Expr::Record {
            schema: SchemaId::new("Assessment", 1),
            fields: BTreeMap::from([
                (
                    "item".to_owned(),
                    Expr::Field {
                        target: Box::new(Expr::Var("row".to_owned())),
                        field: "item".to_owned(),
                    },
                ),
                (
                    "readiness".to_owned(),
                    Expr::Field {
                        target: Box::new(Expr::Var("row".to_owned())),
                        field: "readiness".to_owned(),
                    },
                ),
                (
                    "blocker_count".to_owned(),
                    Expr::Len(Box::new(Expr::Field {
                        target: Box::new(Expr::Var("row".to_owned())),
                        field: "blocked_by".to_owned(),
                    })),
                ),
                (
                    "recommendation".to_owned(),
                    Expr::If {
                        condition: Box::new(Expr::Compare {
                            op: CompareOp::Eq,
                            left: Box::new(Expr::Field {
                                target: Box::new(Expr::Var("row".to_owned())),
                                field: "readiness".to_owned(),
                            }),
                            right: Box::new(Expr::Literal {
                                ty: Type::String,
                                value: Value::String("blocked".to_owned()),
                            }),
                        }),
                        then_branch: Box::new(Expr::Literal {
                            ty: Type::String,
                            value: Value::String("resolve_prerequisites".to_owned()),
                        }),
                        else_branch: Box::new(Expr::Literal {
                            ty: Type::String,
                            value: Value::String("execute_now".to_owned()),
                        }),
                    },
                ),
            ]),
        }),
    };
    let mut type_env = TypeEnv::new();
    type_env.insert("page", Type::record("QueryPage", 1));
    let compiled = compile_expr(
        &map_classify,
        &type_env,
        &schemas,
        &ExprBudget::default(),
        &budget,
        CompileOptions::default(),
    )
    .unwrap();
    let mut eval_env = EvalEnv::new();
    eval_env.insert("page", page_value.clone());
    let assessments = evaluate_expr(
        &compiled,
        &eval_env,
        &schemas,
        &budget,
        &ExprBudget::default(),
    )
    .unwrap();
    let Value::List(assessment_items) = assessments else {
        panic!("expected List<Assessment@1>");
    };
    assert_eq!(assessment_items.len(), 5);
    if let Value::Record(first) = &assessment_items[0] {
        assert_eq!(
            first.fields["readiness"],
            Value::String("blocked".to_owned())
        );
        assert_eq!(first.fields["blocker_count"], Value::I64(1));
        assert_eq!(
            first.fields["recommendation"],
            Value::String("resolve_prerequisites".to_owned())
        );
    } else {
        panic!("expected Assessment@1");
    }
    if let Value::Record(second) = &assessment_items[1] {
        assert_eq!(
            second.fields["readiness"],
            Value::String("ready".to_owned())
        );
        assert_eq!(second.fields["blocker_count"], Value::I64(0));
        assert_eq!(
            second.fields["recommendation"],
            Value::String("execute_now".to_owned())
        );
    } else {
        panic!("expected Assessment@1");
    }

    // 6. Verify Vault bytes are 100% preserved after all read executions.
    let after_digests = snapshot_tree_digests(&vault_root);
    assert_eq!(
        before_digests, after_digests,
        "read-only work.query@1 must preserve all Vault file bytes"
    );
}

#[test]
fn work_query_v1_enforces_capability_limit_group_by_timezone_and_page_byte_bounds() {
    let temp = tempfile::tempdir().unwrap();
    let vault_root = temp.path().join("vault");
    build_synthetic_vault(&vault_root);
    let before_digests = snapshot_tree_digests(&vault_root);

    let tz = chrono_tz::Asia::Shanghai;
    let vault = Vault::load(&vault_root, tz).unwrap();
    let schemas = SchemaRegistry::builtin();
    let budget = ValueBudget::default();
    let descriptor = work_query_v1_descriptor();

    // Missing WorkspaceRead capability fails closed.
    let denied_ctx = V2ReadContext {
        vault: &vault,
        granted_capabilities: &[],
        schemas: &schemas,
        budget: &budget,
        expected_vault_fingerprint: None,
    };
    let valid_inputs = WorkQueryV1Input::preset("overdue", as_of(), tz).to_action_inputs();
    assert!(matches!(
        execute_work_query_v1(&descriptor, &valid_inputs, &denied_ctx),
        Err(V2ActionError::MissingCapability {
            capability: V2ActionCapability::WorkspaceRead,
            ..
        })
    ));

    let ctx = V2ReadContext {
        granted_capabilities: &[V2ActionCapability::WorkspaceRead],
        ..denied_ctx
    };

    // Limit > 50 or <= 0 fails closed with BudgetExceeded.
    let over_limit = WorkQueryV1Input::preset("overdue", as_of(), tz)
        .with_limit(51)
        .to_action_inputs();
    assert!(matches!(
        execute_work_query_v1(&descriptor, &over_limit, &ctx),
        Err(V2ActionError::BudgetExceeded { .. })
    ));

    let zero_limit = WorkQueryV1Input::preset("overdue", as_of(), tz)
        .with_limit(0)
        .to_action_inputs();
    assert!(matches!(
        execute_work_query_v1(&descriptor, &zero_limit, &ctx),
        Err(V2ActionError::BudgetExceeded { .. })
    ));

    // query_json requesting limit > 50 fails closed.
    let json_over_limit =
        WorkQueryV1Input::query_json(r#"{"version":1,"limit":51}"#, as_of(), tz).to_action_inputs();
    assert!(matches!(
        execute_work_query_v1(&descriptor, &json_over_limit, &ctx),
        Err(V2ActionError::BudgetExceeded { .. })
    ));

    // query_json requesting group_by fails closed (work.query@1 returns flat List<Record>).
    let grouped =
        WorkQueryV1Input::query_json(r#"{"version":1,"group_by":"project"}"#, as_of(), tz)
            .to_action_inputs();
    assert!(matches!(
        execute_work_query_v1(&descriptor, &grouped, &ctx),
        Err(V2ActionError::QueryRejected { .. })
    ));

    // Mismatched timezone fails closed.
    let wrong_tz = WorkQueryV1Input::preset("overdue", as_of(), chrono_tz::UTC).to_action_inputs();
    assert!(matches!(
        execute_work_query_v1(&descriptor, &wrong_tz, &ctx),
        Err(V2ActionError::QueryRejected { .. })
    ));

    // Phase 2 32 KiB page size ceiling propagates cleanly as BudgetExceeded.
    let huge_dir = temp.path().join("huge-vault");
    for i in 1..=50_u32 {
        let id = format!("53000000-0000-4000-8000-{i:012x}");
        let long_title = format!("Item {i:02} {}", "x".repeat(160));
        let tags: Vec<String> = (0..8)
            .map(|t| format!("tag-{i:02}-{t}-{}", "y".repeat(60)))
            .collect();
        write_file(
            &huge_dir,
            &format!("work-items/{id}.md"),
            &format!(
                "---\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: todo\ntags: [{}]\n---\n# {long_title}\n",
                tags.join(", ")
            ),
        );
    }
    let huge_vault = Vault::load(&huge_dir, tz).unwrap();
    let huge_ctx = V2ReadContext {
        vault: &huge_vault,
        granted_capabilities: &[V2ActionCapability::WorkspaceRead],
        schemas: &schemas,
        budget: &budget,
        expected_vault_fingerprint: None,
    };
    let all_50 =
        WorkQueryV1Input::query_json(r#"{"version":1,"limit":50}"#, as_of(), tz).to_action_inputs();
    assert!(matches!(
        execute_work_query_v1(&descriptor, &all_50, &huge_ctx),
        Err(V2ActionError::BudgetExceeded { .. })
    ));

    // Verify original synthetic Vault bytes untouched.
    assert_eq!(before_digests, snapshot_tree_digests(&vault_root));
}

#[test]
fn work_query_v1_matches_repository_workitem_query_fixture_without_modifying_bytes() {
    let fixture = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/workitem-query/vault"
    ));
    let before = snapshot_tree_digests(fixture);

    let schemas = SchemaRegistry::builtin();
    let budget = ValueBudget::default();
    let tz = chrono_tz::Asia::Shanghai;
    let inputs = WorkQueryV1Input::preset("overdue", as_of(), tz).to_action_inputs();

    let exec = execute_work_query_v1_from_vault_path(
        fixture,
        tz,
        &inputs,
        &[V2ActionCapability::WorkspaceRead],
        &schemas,
        &budget,
    )
    .unwrap();

    let public_page = VaultQueries::new(fixture, tz)
        .query_work_items(
            &ValidatedQuery::preset(work_query::Preset::Overdue),
            QueryContext::new(tz, as_of()).unwrap(),
        )
        .unwrap();
    assert_eq!(exec.raw_page_json, public_page.json());

    let vault = Vault::load(fixture, tz).unwrap();
    assert_eq!(exec.vault_fingerprint, vault_work_item_fingerprint(&vault));
    let public_res = public_page.into_result().unwrap();
    let Value::Record(page_rec) = &exec.output.outputs["page"] else {
        panic!("expected QueryPage@1");
    };
    let Value::List(v2_rows) = &page_rec.fields["rows"] else {
        panic!("expected List");
    };
    assert_eq!(v2_rows.len(), 2);
    for (v2_row, pub_row) in v2_rows.iter().zip(public_res.groups[0].rows.iter()) {
        assert_row_parity(v2_row, pub_row, &vault);
    }

    // Also verify timezone sensitivity: `today` at 2026-11-24T15:30:00Z differs between Asia/Shanghai and UTC,
    // and `work.query@1` matches public `query_work_items` under both timezones.
    for (zone, expected_count) in [
        (chrono_tz::Asia::Shanghai, 4usize),
        (chrono_tz::UTC, 5usize),
    ] {
        let tz_inputs = WorkQueryV1Input::preset("today", as_of(), zone).to_action_inputs();
        let tz_exec = execute_work_query_v1_from_vault_path(
            fixture,
            zone,
            &tz_inputs,
            &[V2ActionCapability::WorkspaceRead],
            &schemas,
            &budget,
        )
        .unwrap();
        let tz_public = VaultQueries::new(fixture, zone)
            .query_work_items(
                &ValidatedQuery::preset(work_query::Preset::Today),
                QueryContext::new(zone, as_of()).unwrap(),
            )
            .unwrap();
        assert_eq!(tz_exec.raw_page_json, tz_public.json());
        let Value::Record(rec) = &tz_exec.output.outputs["page"] else {
            panic!("expected QueryPage@1");
        };
        let Value::List(rows) = &rec.fields["rows"] else {
            panic!("expected List");
        };
        assert_eq!(rows.len(), expected_count);
    }

    assert_eq!(before, snapshot_tree_digests(fixture));
}
