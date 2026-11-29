use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use mcbtodo_workflow::v2::{
    ArtifactRef, CodecError, CompareOp, CompileOptions, DurationValue, EntityKind, EntityRef,
    EvalEnv, Expr, ExprBudget, ExprError, MAX_ARTIFACT_BYTES, MAX_DURATION_MS, RecordField,
    RecordSchema, RecordValue, SchemaId, SchemaRegistry, Type, TypeEnv, TypeError,
    V2ActionCapability, V2ActionDescriptor, V2ActionError, V2ActionRegistry, Value, ValueBudget,
    canonical_digest, compile_expr, decode_canonical, encode_canonical, evaluate_expr,
    validate_value,
};
use uuid::Uuid;

const SAMPLE_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SAMPLE_SHA_2: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(0x4600_0000_0000_4000_8000_0000_0000_0000 + n)
}

fn instant(raw: &str) -> DateTime<Utc> {
    raw.parse::<DateTime<Utc>>().unwrap()
}

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn sample_deadline_date() -> Value {
    Value::Record(RecordValue {
        schema: SchemaId::new("Deadline", 1),
        fields: BTreeMap::from([
            ("kind".to_owned(), Value::String("date".to_owned())),
            (
                "date".to_owned(),
                Value::some(Value::Date(date(2026, 11, 23))),
            ),
            ("instant".to_owned(), Value::none()),
            ("timezone".to_owned(), Value::none()),
        ]),
    })
}

fn sample_work_item_row(n: u128, readiness: &str, blockers: Vec<Uuid>) -> Value {
    Value::Record(RecordValue {
        schema: SchemaId::new("WorkItemRow", 1),
        fields: BTreeMap::from([
            (
                "item".to_owned(),
                Value::EntityRef(EntityRef {
                    kind: EntityKind::WorkItem,
                    id: uuid(n),
                    revision: Some(SAMPLE_SHA.to_owned()),
                }),
            ),
            ("source".to_owned(), Value::String("native".to_owned())),
            ("title".to_owned(), Value::String(format!("Item {n}"))),
            ("status".to_owned(), Value::String("todo".to_owned())),
            ("priority".to_owned(), Value::String("high".to_owned())),
            ("readiness".to_owned(), Value::String(readiness.to_owned())),
            (
                "blocked_by".to_owned(),
                Value::List(
                    blockers
                        .into_iter()
                        .map(|id| {
                            Value::EntityRef(EntityRef {
                                kind: EntityKind::WorkItem,
                                id,
                                revision: None,
                            })
                        })
                        .collect(),
                ),
            ),
            (
                "effective_project".to_owned(),
                Value::some(Value::EntityRef(EntityRef {
                    kind: EntityKind::Project,
                    id: uuid(100),
                    revision: None,
                })),
            ),
            ("parent".to_owned(), Value::none()),
            (
                "tags".to_owned(),
                Value::List(vec![Value::String("phase5".to_owned())]),
            ),
            ("estimated_minutes".to_owned(), Value::some(Value::I64(45))),
            ("deadline".to_owned(), Value::some(sample_deadline_date())),
            (
                "planned_start".to_owned(),
                Value::some(Value::Instant(instant("2026-11-24T01:00:00Z"))),
            ),
            (
                "planned_end".to_owned(),
                Value::some(Value::Instant(instant("2026-11-24T02:00:00Z"))),
            ),
        ]),
    })
}

#[test]
fn canonical_codec_round_trips_all_v2_types_deterministically() {
    let mut schemas = SchemaRegistry::builtin();
    schemas
        .register(
            RecordSchema::new(
                SchemaId::new("AllTypes", 1),
                [
                    RecordField {
                        name: "flag".to_owned(),
                        ty: Type::Bool,
                        sensitive: false,
                    },
                    RecordField {
                        name: "count".to_owned(),
                        ty: Type::I64,
                        sensitive: false,
                    },
                    RecordField {
                        name: "text".to_owned(),
                        ty: Type::String,
                        sensitive: false,
                    },
                    RecordField {
                        name: "id".to_owned(),
                        ty: Type::Uuid,
                        sensitive: false,
                    },
                    RecordField {
                        name: "day".to_owned(),
                        ty: Type::Date,
                        sensitive: false,
                    },
                    RecordField {
                        name: "at".to_owned(),
                        ty: Type::Instant,
                        sensitive: false,
                    },
                    RecordField {
                        name: "span".to_owned(),
                        ty: Type::Duration,
                        sensitive: false,
                    },
                    RecordField {
                        name: "opt_none".to_owned(),
                        ty: Type::option(Type::String),
                        sensitive: false,
                    },
                    RecordField {
                        name: "opt_some".to_owned(),
                        ty: Type::option(Type::I64),
                        sensitive: false,
                    },
                    RecordField {
                        name: "empty_list".to_owned(),
                        ty: Type::list(Type::String),
                        sensitive: false,
                    },
                    RecordField {
                        name: "items".to_owned(),
                        ty: Type::list(Type::String),
                        sensitive: false,
                    },
                    RecordField {
                        name: "entity".to_owned(),
                        ty: Type::entity_ref(EntityKind::WorkItem),
                        sensitive: false,
                    },
                    RecordField {
                        name: "artifact".to_owned(),
                        ty: Type::ArtifactRef,
                        sensitive: false,
                    },
                ],
            )
            .unwrap(),
        )
        .unwrap();
    schemas.validate_all().unwrap();

    let budget = ValueBudget::default();
    let ty = Type::record("AllTypes", 1);

    let pairs = vec![
        ("flag", Value::Bool(true)),
        ("count", Value::I64(-42)),
        ("text", Value::String("检查 ✓\n".to_owned())),
        ("id", Value::Uuid(uuid(1))),
        ("day", Value::Date(date(2026, 11, 24))),
        ("at", Value::Instant(instant("2026-11-24T15:30:00Z"))),
        (
            "span",
            Value::Duration(DurationValue::from_millis(90_000).unwrap()),
        ),
        ("opt_none", Value::none()),
        ("opt_some", Value::some(Value::I64(7))),
        ("empty_list", Value::List(vec![])),
        (
            "items",
            Value::List(vec![
                Value::String("second".to_owned()),
                Value::String("first".to_owned()),
            ]),
        ),
        (
            "entity",
            Value::EntityRef(EntityRef {
                kind: EntityKind::WorkItem,
                id: uuid(2),
                revision: Some(SAMPLE_SHA.to_owned()),
            }),
        ),
        (
            "artifact",
            Value::ArtifactRef(ArtifactRef {
                digest: SAMPLE_SHA_2.to_owned(),
                media_type: "text/markdown".to_owned(),
                size_bytes: 512,
            }),
        ),
    ];

    let forward = Value::Record(RecordValue {
        schema: SchemaId::new("AllTypes", 1),
        fields: pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    });
    let reverse = Value::Record(RecordValue {
        schema: SchemaId::new("AllTypes", 1),
        fields: pairs
            .iter()
            .rev()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    });

    let bytes_a = encode_canonical(&forward, &ty, &schemas, &budget).unwrap();
    let bytes_b = encode_canonical(&reverse, &ty, &schemas, &budget).unwrap();
    assert_eq!(
        bytes_a, bytes_b,
        "canonical bytes must ignore insertion order"
    );
    assert_eq!(
        canonical_digest(&forward, &ty, &schemas, &budget).unwrap(),
        canonical_digest(&reverse, &ty, &schemas, &budget).unwrap()
    );

    // Explicitly distinguishes Option::None vs empty List vs missing field.
    let encoded_str = std::str::from_utf8(&bytes_a).unwrap();
    assert!(encoded_str.contains(r#""opt_none":{"kind":"none"}"#));
    assert!(encoded_str.contains(r#""empty_list":{"kind":"list","items":[]}"#));

    let decoded = decode_canonical(&bytes_a, &ty, &schemas, &budget).unwrap();
    assert_eq!(decoded, forward);
    assert_eq!(
        encode_canonical(&decoded, &ty, &schemas, &budget).unwrap(),
        bytes_a
    );

    // List order is significant.
    let mut reordered = forward.clone();
    if let Value::Record(ref mut rec) = reordered {
        rec.fields.insert(
            "items".to_owned(),
            Value::List(vec![
                Value::String("first".to_owned()),
                Value::String("second".to_owned()),
            ]),
        );
    }
    assert_ne!(
        canonical_digest(&forward, &ty, &schemas, &budget).unwrap(),
        canonical_digest(&reordered, &ty, &schemas, &budget).unwrap()
    );
}

#[test]
fn closed_record_version_field_and_reference_validation_reject_invalid_values() {
    let schemas = SchemaRegistry::builtin();
    let budget = ValueBudget::default();
    let deadline_ty = Type::record("Deadline", 1);

    // Wrong schema version.
    let wrong_version = Value::Record(RecordValue {
        schema: SchemaId::new("Deadline", 2),
        fields: BTreeMap::from([
            ("kind".to_owned(), Value::String("date".to_owned())),
            ("date".to_owned(), Value::none()),
            ("instant".to_owned(), Value::none()),
            ("timezone".to_owned(), Value::none()),
        ]),
    });
    assert!(matches!(
        validate_value(&wrong_version, &deadline_ty, &schemas, &budget),
        Err(TypeError::SchemaMismatch { .. })
    ));

    // Unknown schema version in expected type.
    assert!(matches!(
        validate_value(
            &wrong_version,
            &Type::record("Deadline", 2),
            &schemas,
            &budget
        ),
        Err(TypeError::UnknownSchema(_))
    ));

    // Missing required field (even when its type is Option<T>).
    let missing_field = Value::Record(RecordValue {
        schema: SchemaId::new("Deadline", 1),
        fields: BTreeMap::from([
            ("kind".to_owned(), Value::String("date".to_owned())),
            ("date".to_owned(), Value::none()),
            ("instant".to_owned(), Value::none()),
        ]),
    });
    assert!(matches!(
        validate_value(&missing_field, &deadline_ty, &schemas, &budget),
        Err(TypeError::MissingField { ref field, .. }) if field == "timezone"
    ));

    // Unknown extra field on closed record.
    let extra_field = Value::Record(RecordValue {
        schema: SchemaId::new("Deadline", 1),
        fields: BTreeMap::from([
            ("kind".to_owned(), Value::String("date".to_owned())),
            ("date".to_owned(), Value::none()),
            ("instant".to_owned(), Value::none()),
            ("timezone".to_owned(), Value::none()),
            ("extra".to_owned(), Value::Bool(true)),
        ]),
    });
    assert!(matches!(
        validate_value(&extra_field, &deadline_ty, &schemas, &budget),
        Err(TypeError::UnknownField { ref field, .. }) if field == "extra"
    ));

    // Bad EntityRef kind and bad SHA-256 revision.
    let wrong_kind = Value::EntityRef(EntityRef {
        kind: EntityKind::Project,
        id: uuid(1),
        revision: None,
    });
    assert!(matches!(
        validate_value(
            &wrong_kind,
            &Type::entity_ref(EntityKind::WorkItem),
            &schemas,
            &budget
        ),
        Err(TypeError::TypeMismatch { .. })
    ));

    let bad_rev = Value::EntityRef(EntityRef {
        kind: EntityKind::WorkItem,
        id: uuid(1),
        revision: Some("NOT_A_SHA".to_owned()),
    });
    assert!(matches!(
        validate_value(
            &bad_rev,
            &Type::entity_ref(EntityKind::WorkItem),
            &schemas,
            &budget
        ),
        Err(TypeError::InvalidReference { .. })
    ));

    // Bad ArtifactRef size & media type.
    let oversized_artifact = Value::ArtifactRef(ArtifactRef {
        digest: SAMPLE_SHA.to_owned(),
        media_type: "text/plain".to_owned(),
        size_bytes: MAX_ARTIFACT_BYTES + 1,
    });
    assert!(matches!(
        validate_value(&oversized_artifact, &Type::ArtifactRef, &schemas, &budget),
        Err(TypeError::InvalidReference { .. })
    ));

    // Recursive record cycle rejected by SchemaRegistry.
    let mut cyclic = SchemaRegistry::new();
    cyclic
        .register(
            RecordSchema::new(
                SchemaId::new("Node", 1),
                [RecordField {
                    name: "next".to_owned(),
                    ty: Type::option(Type::record("Node", 1)),
                    sensitive: false,
                }],
            )
            .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        cyclic.validate_all(),
        Err(TypeError::SchemaCycle(_))
    ));
}

#[test]
fn canonical_decoder_rejects_duplicate_keys_invalid_utf8_overflow_and_bounds() {
    let schemas = SchemaRegistry::builtin();
    let budget = ValueBudget::default();

    // Invalid UTF-8.
    assert!(matches!(
        decode_canonical(&[0xff, 0xfe, 0xfd], &Type::String, &schemas, &budget),
        Err(CodecError::InvalidUtf8(_))
    ));

    // Duplicate key at envelope level.
    let dup_top = br#"{"kind":"i64","value":1,"value":2}"#;
    assert!(matches!(
        decode_canonical(dup_top, &Type::I64, &schemas, &budget),
        Err(CodecError::Syntax(msg)) if msg.contains("duplicate key")
    ));

    // Duplicate key inside record fields.
    let dup_record = br#"{"kind":"record","schema":"Deadline","version":1,"fields":{"kind":{"kind":"string","value":"date"},"kind":{"kind":"string","value":"date_time"},"date":{"kind":"none"},"instant":{"kind":"none"},"timezone":{"kind":"none"}}}"#;
    assert!(matches!(
        decode_canonical(dup_record, &Type::record("Deadline", 1), &schemas, &budget),
        Err(CodecError::Syntax(msg)) if msg.contains("duplicate key")
    ));

    // Unknown envelope field.
    let extra_env = br#"{"kind":"i64","value":1,"extra":true}"#;
    assert!(matches!(
        decode_canonical(extra_env, &Type::I64, &schemas, &budget),
        Err(CodecError::InvalidEncoding(msg)) if msg.contains("unknown field")
    ));

    // Integer overflow (> i64::MAX) and float rejection.
    let overflow_i64 = br#"{"kind":"i64","value":9223372036854775808}"#;
    assert!(matches!(
        decode_canonical(overflow_i64, &Type::I64, &schemas, &budget),
        Err(CodecError::InvalidEncoding(msg)) if msg.contains("overflow")
    ));
    let float_i64 = br#"{"kind":"i64","value":1.5}"#;
    assert!(matches!(
        decode_canonical(float_i64, &Type::I64, &schemas, &budget),
        Err(CodecError::Syntax(msg)) if msg.contains("floating-point")
    ));

    // Duration overflow bound.
    let huge_dur = format!(
        r#"{{"kind":"duration","milliseconds":{}}}"#,
        MAX_DURATION_MS + 1
    );
    assert!(matches!(
        decode_canonical(huge_dur.as_bytes(), &Type::Duration, &schemas, &budget),
        Err(CodecError::Type(TypeError::ScalarOutOfBounds { .. }))
    ));

    // Non-canonical UUID (uppercase) and non-UTC Instant (+08:00).
    let upper_uuid = br#"{"kind":"uuid","value":"46000000-0000-4000-8000-00000000000A"}"#;
    assert!(matches!(
        decode_canonical(upper_uuid, &Type::Uuid, &schemas, &budget),
        Err(CodecError::InvalidEncoding(_))
    ));
    let non_utc = br#"{"kind":"instant","value":"2026-11-24T23:30:00+08:00"}"#;
    assert!(matches!(
        decode_canonical(non_utc, &Type::Instant, &schemas, &budget),
        Err(CodecError::InvalidEncoding(_))
    ));

    // Trailing garbage rejected.
    let trailing = br#"{"kind":"bool","value":true} trailing"#;
    assert!(matches!(
        decode_canonical(trailing, &Type::Bool, &schemas, &budget),
        Err(CodecError::Syntax(_))
    ));

    // Collection length, depth, and encoded byte budgets.
    let tight = ValueBudget {
        max_depth: 3,
        max_list_len: 2,
        max_record_fields: 4,
        max_string_bytes: 16,
        max_encoded_bytes: 128,
        max_nodes: 32,
    };

    let list_too_long = Value::List(vec![Value::I64(1), Value::I64(2), Value::I64(3)]);
    assert!(matches!(
        encode_canonical(&list_too_long, &Type::list(Type::I64), &schemas, &tight),
        Err(CodecError::Type(TypeError::ListLengthExceeded { .. }))
    ));

    let too_deep = Value::some(Value::some(Value::some(Value::I64(1))));
    let deep_ty = Type::option(Type::option(Type::option(Type::I64)));
    assert!(matches!(
        encode_canonical(&too_deep, &deep_ty, &schemas, &tight),
        Err(CodecError::Type(TypeError::DepthLimitExceeded { .. }))
    ));

    let tiny_bytes = ValueBudget {
        max_encoded_bytes: 20,
        ..ValueBudget::default()
    };
    let s = Value::String("exceeds twenty bytes easily".to_owned());
    assert!(matches!(
        encode_canonical(&s, &Type::String, &schemas, &tiny_bytes),
        Err(CodecError::ByteBudgetExceeded { .. })
    ));
    let valid_bytes =
        encode_canonical(&s, &Type::String, &schemas, &ValueBudget::default()).unwrap();
    assert!(matches!(
        decode_canonical(&valid_bytes, &Type::String, &schemas, &tiny_bytes),
        Err(CodecError::ByteBudgetExceeded { .. })
    ));
}

#[test]
fn restricted_expressions_classify_rows_with_explicit_inputs_and_enforce_safety() {
    let schemas = SchemaRegistry::builtin();
    let value_budget = ValueBudget::default();
    let expr_budget = ExprBudget::default();

    // Classify a WorkItemRow@1 -> Assessment@1 using explicit clock input `as_of`.
    let classify_ast = Expr::Record {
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
                    then_branch: Box::new(Expr::Concat(vec![
                        Expr::Literal {
                            ty: Type::String,
                            value: Value::String("Unblock ".to_owned()),
                        },
                        Expr::I64ToString(Box::new(Expr::Len(Box::new(Expr::Field {
                            target: Box::new(Expr::Var("row".to_owned())),
                            field: "blocked_by".to_owned(),
                        })))),
                        Expr::Literal {
                            ty: Type::String,
                            value: Value::String(" prerequisite(s)".to_owned()),
                        },
                    ])),
                    else_branch: Box::new(Expr::MatchOption {
                        value: Box::new(Expr::Field {
                            target: Box::new(Expr::Var("row".to_owned())),
                            field: "planned_start".to_owned(),
                        }),
                        some_var: "start".to_owned(),
                        some_branch: Box::new(Expr::If {
                            condition: Box::new(Expr::Compare {
                                op: CompareOp::Lt,
                                left: Box::new(Expr::Var("start".to_owned())),
                                right: Box::new(Expr::Var("as_of".to_owned())),
                            }),
                            then_branch: Box::new(Expr::Literal {
                                ty: Type::String,
                                value: Value::String(
                                    "Start immediately (past planned start)".to_owned(),
                                ),
                            }),
                            else_branch: Box::new(Expr::Literal {
                                ty: Type::String,
                                value: Value::String("Ready for scheduled slot".to_owned()),
                            }),
                        }),
                        none_branch: Box::new(Expr::Literal {
                            ty: Type::String,
                            value: Value::String("Schedule and execute".to_owned()),
                        }),
                    }),
                },
            ),
        ]),
    };

    let mut env = TypeEnv::new();
    env.insert("row", Type::record("WorkItemRow", 1));
    env.insert("as_of", Type::Instant);

    let compiled = compile_expr(
        &classify_ast,
        &env,
        &schemas,
        &expr_budget,
        &value_budget,
        CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(compiled.output_type(), &Type::record("Assessment", 1));

    let blocked_row = sample_work_item_row(2, "blocked", vec![uuid(9), uuid(10)]);
    let mut eval_env = EvalEnv::new();
    eval_env.insert("row", blocked_row);
    eval_env.insert("as_of", Value::Instant(instant("2026-11-24T15:30:00Z")));

    let out = evaluate_expr(&compiled, &eval_env, &schemas, &value_budget, &expr_budget).unwrap();
    let Value::Record(rec) = out else {
        panic!("expected Assessment@1 record");
    };
    assert_eq!(rec.schema, SchemaId::new("Assessment", 1));
    assert_eq!(rec.fields["readiness"], Value::String("blocked".to_owned()));
    assert_eq!(rec.fields["blocker_count"], Value::I64(2));
    assert_eq!(
        rec.fields["recommendation"],
        Value::String("Unblock 2 prerequisite(s)".to_owned())
    );

    // Ready row with planned_start < as_of.
    let ready_row = sample_work_item_row(10, "ready", vec![]);
    eval_env.insert("row", ready_row);
    let out = evaluate_expr(&compiled, &eval_env, &schemas, &value_budget, &expr_budget).unwrap();
    let Value::Record(rec) = out else {
        panic!("expected Assessment@1 record");
    };
    assert_eq!(rec.fields["blocker_count"], Value::I64(0));
    assert_eq!(
        rec.fields["recommendation"],
        Value::String("Start immediately (past planned start)".to_owned())
    );
}

#[test]
fn expression_compiler_and_evaluator_reject_unknown_fields_coercions_leaks_and_budgets() {
    let mut schemas = SchemaRegistry::builtin();
    schemas
        .register(
            RecordSchema::new(
                SchemaId::new("SecretDoc", 1),
                [
                    RecordField {
                        name: "title".to_owned(),
                        ty: Type::String,
                        sensitive: false,
                    },
                    RecordField {
                        name: "private_body".to_owned(),
                        ty: Type::String,
                        sensitive: true,
                    },
                ],
            )
            .unwrap(),
        )
        .unwrap();

    let value_budget = ValueBudget::default();
    let expr_budget = ExprBudget::default();
    let mut env = TypeEnv::new();
    env.insert("doc", Type::record("SecretDoc", 1));
    env.insert("nums", Type::list(Type::I64));

    // Unknown field rejected at compile time.
    let unknown_field = Expr::Field {
        target: Box::new(Expr::Var("doc".to_owned())),
        field: "does_not_exist".to_owned(),
    };
    assert!(matches!(
        compile_expr(
            &unknown_field,
            &env,
            &schemas,
            &expr_budget,
            &value_budget,
            CompileOptions::default()
        ),
        Err(ExprError::UnknownField { .. })
    ));

    // Implicit coercion rejected (`i64 == string`).
    let bad_cmp = Expr::Compare {
        op: CompareOp::Eq,
        left: Box::new(Expr::Literal {
            ty: Type::I64,
            value: Value::I64(1),
        }),
        right: Box::new(Expr::Literal {
            ty: Type::String,
            value: Value::String("1".to_owned()),
        }),
    };
    assert!(matches!(
        compile_expr(
            &bad_cmp,
            &env,
            &schemas,
            &expr_budget,
            &value_budget,
            CompileOptions::default()
        ),
        Err(ExprError::TypeMismatch { .. })
    ));

    // Mismatched `if` branch types rejected.
    let bad_if = Expr::If {
        condition: Box::new(Expr::Literal {
            ty: Type::Bool,
            value: Value::Bool(true),
        }),
        then_branch: Box::new(Expr::Literal {
            ty: Type::I64,
            value: Value::I64(1),
        }),
        else_branch: Box::new(Expr::Literal {
            ty: Type::String,
            value: Value::String("no".to_owned()),
        }),
    };
    assert!(matches!(
        compile_expr(
            &bad_if,
            &env,
            &schemas,
            &expr_budget,
            &value_budget,
            CompileOptions::default()
        ),
        Err(ExprError::BranchTypeMismatch { .. })
    ));

    // Sensitive field leakage rejected by default, permitted only when opted in.
    let leak = Expr::Field {
        target: Box::new(Expr::Var("doc".to_owned())),
        field: "private_body".to_owned(),
    };
    assert!(matches!(
        compile_expr(
            &leak,
            &env,
            &schemas,
            &expr_budget,
            &value_budget,
            CompileOptions {
                allow_sensitive_output: false
            }
        ),
        Err(ExprError::SensitiveFieldLeak { .. })
    ));
    let allowed = compile_expr(
        &leak,
        &env,
        &schemas,
        &expr_budget,
        &value_budget,
        CompileOptions {
            allow_sensitive_output: true,
        },
    )
    .unwrap();
    assert!(allowed.is_sensitive());

    // Step budget exceeded and integer overflow in SumI64.
    let sum_expr = Expr::SumI64 {
        list: Box::new(Expr::Var("nums".to_owned())),
        item_var: "n".to_owned(),
        body: Box::new(Expr::Var("n".to_owned())),
    };
    let mut sum_env = TypeEnv::new();
    sum_env.insert("nums", Type::list(Type::I64));
    let compiled_sum = compile_expr(
        &sum_expr,
        &sum_env,
        &schemas,
        &expr_budget,
        &value_budget,
        CompileOptions::default(),
    )
    .unwrap();

    let mut eval_overflow = EvalEnv::new();
    eval_overflow.insert(
        "nums",
        Value::List(vec![Value::I64(i64::MAX), Value::I64(1)]),
    );
    assert!(matches!(
        evaluate_expr(
            &compiled_sum,
            &eval_overflow,
            &schemas,
            &value_budget,
            &expr_budget
        ),
        Err(ExprError::IntegerOverflow { .. })
    ));

    let mut eval_many = EvalEnv::new();
    eval_many.insert("nums", Value::List((0..20).map(Value::I64).collect()));
    let tiny_steps = ExprBudget {
        max_steps: 5,
        ..ExprBudget::default()
    };
    assert!(matches!(
        evaluate_expr(
            &compiled_sum,
            &eval_many,
            &schemas,
            &value_budget,
            &tiny_steps
        ),
        Err(ExprError::StepBudgetExceeded { limit: 5 })
    ));

    // Memory budget exceeded.
    let tiny_mem = ExprBudget {
        max_memory_bytes: 32,
        ..ExprBudget::default()
    };
    assert!(matches!(
        evaluate_expr(
            &compiled_sum,
            &eval_many,
            &schemas,
            &value_budget,
            &tiny_mem
        ),
        Err(ExprError::MemoryBudgetExceeded { limit: 32 })
    ));
}

#[test]
fn v2_action_registry_pins_work_query_v1_contract_and_rejects_unauthorized_calls() {
    let schemas = SchemaRegistry::builtin();
    let registry = V2ActionRegistry::builtin(&schemas);
    let descriptor = registry.resolve("work.query", 1, &schemas).unwrap();
    let binding_a = descriptor.binding(&schemas).unwrap();
    let binding_b = descriptor.binding(&schemas).unwrap();
    assert_eq!(binding_a, binding_b);
    assert_eq!(binding_a.descriptor_digest.len(), 64);

    assert!(matches!(
        registry.resolve("work.query", 2, &schemas),
        Err(V2ActionError::UnknownAction { .. })
    ));

    // Capability gate fails closed.
    assert!(matches!(
        descriptor.check_capabilities(&[]),
        Err(V2ActionError::MissingCapability {
            capability: V2ActionCapability::WorkspaceRead,
            ..
        })
    ));
    descriptor
        .check_capabilities(&[V2ActionCapability::WorkspaceRead])
        .unwrap();

    // Tampered descriptor contract fails validation.
    let invalid = V2ActionDescriptor {
        capabilities: vec![],
        ..descriptor.clone()
    };
    assert!(matches!(
        invalid.validate(&schemas),
        Err(V2ActionError::InvalidContract { .. })
    ));
}

#[test]
fn expression_supports_entity_artifact_option_list_aggregates_and_ast_budgets() {
    let schemas = SchemaRegistry::builtin();
    let vb = ValueBudget::default();
    let eb = ExprBudget::default();

    let mut env = TypeEnv::new();
    env.insert("rows", Type::list(Type::record("WorkItemRow", 1)));
    env.insert("artifact", Type::ArtifactRef);
    env.insert("as_of", Type::Instant);

    // Count blocked rows using `Any`/`Count`/`Filter`/`IsSome`/`Coalesce`/`EntityRef` fields.
    let blocked_count = Expr::Count {
        list: Box::new(Expr::Var("rows".to_owned())),
        item_var: "r".to_owned(),
        predicate: Box::new(Expr::And(vec![
            Expr::Not(Box::new(Expr::IsEmpty(Box::new(Expr::Field {
                target: Box::new(Expr::Var("r".to_owned())),
                field: "blocked_by".to_owned(),
            })))),
            Expr::IsSome(Box::new(Expr::Field {
                target: Box::new(Expr::Field {
                    target: Box::new(Expr::Var("r".to_owned())),
                    field: "item".to_owned(),
                }),
                field: "revision".to_owned(),
            })),
            Expr::Contains {
                haystack: Box::new(Expr::Field {
                    target: Box::new(Expr::Var("r".to_owned())),
                    field: "tags".to_owned(),
                }),
                needle: Box::new(Expr::Literal {
                    ty: Type::String,
                    value: Value::String("phase5".to_owned()),
                }),
            },
        ])),
    };
    let compiled = compile_expr(
        &blocked_count,
        &env,
        &schemas,
        &eb,
        &vb,
        CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(compiled.output_type(), &Type::I64);

    let mut eval_env = EvalEnv::new();
    eval_env.insert(
        "rows",
        Value::List(vec![
            sample_work_item_row(2, "blocked", vec![uuid(9)]),
            sample_work_item_row(3, "ready", vec![]),
        ]),
    );
    eval_env.insert(
        "artifact",
        Value::ArtifactRef(ArtifactRef {
            digest: SAMPLE_SHA.to_owned(),
            media_type: "text/markdown".to_owned(),
            size_bytes: 256,
        }),
    );
    eval_env.insert("as_of", Value::Instant(instant("2026-11-24T15:30:00Z")));

    assert_eq!(
        evaluate_expr(&compiled, &eval_env, &schemas, &vb, &eb).unwrap(),
        Value::I64(1)
    );

    // ArtifactRef projection + ordering check.
    let artifact_size_ok = Expr::Compare {
        op: CompareOp::Ge,
        left: Box::new(Expr::Field {
            target: Box::new(Expr::Var("artifact".to_owned())),
            field: "size_bytes".to_owned(),
        }),
        right: Box::new(Expr::Literal {
            ty: Type::I64,
            value: Value::I64(256),
        }),
    };
    let compiled_art = compile_expr(
        &artifact_size_ok,
        &env,
        &schemas,
        &eb,
        &vb,
        CompileOptions::default(),
    )
    .unwrap();
    assert_eq!(
        evaluate_expr(&compiled_art, &eval_env, &schemas, &vb, &eb).unwrap(),
        Value::Bool(true)
    );

    // Missing runtime input and unexpected runtime input rejected.
    let mut missing_env = eval_env.clone();
    missing_env.bindings.remove("as_of");
    assert!(matches!(
        evaluate_expr(&compiled_art, &missing_env, &schemas, &vb, &eb),
        Err(ExprError::MissingRuntimeInput(name)) if name == "as_of"
    ));

    let mut extra_env = eval_env;
    extra_env.insert("extra", Value::Bool(true));
    assert!(matches!(
        evaluate_expr(&compiled_art, &extra_env, &schemas, &vb, &eb),
        Err(ExprError::UnexpectedRuntimeInput(name)) if name == "extra"
    ));

    // Ordering `<` on Bool rejected.
    let bad_order = Expr::Compare {
        op: CompareOp::Lt,
        left: Box::new(Expr::Literal {
            ty: Type::Bool,
            value: Value::Bool(false),
        }),
        right: Box::new(Expr::Literal {
            ty: Type::Bool,
            value: Value::Bool(true),
        }),
    };
    assert!(matches!(
        compile_expr(
            &bad_order,
            &env,
            &schemas,
            &eb,
            &vb,
            CompileOptions::default()
        ),
        Err(ExprError::UnsupportedOperator { .. })
    ));

    // AST depth budget enforced at compile time.
    let mut nested = Expr::Literal {
        ty: Type::Bool,
        value: Value::Bool(true),
    };
    for _ in 0..6 {
        nested = Expr::Not(Box::new(nested));
    }
    let tiny_ast = ExprBudget {
        max_ast_depth: 4,
        ..ExprBudget::default()
    };
    assert!(matches!(
        compile_expr(
            &nested,
            &env,
            &schemas,
            &tiny_ast,
            &vb,
            CompileOptions::default()
        ),
        Err(ExprError::AstDepthExceeded { limit: 4, .. })
    ));
}
