use std::{fs, path::Path};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use mcbtodo_application::{
    VaultQueries,
    work_query::{
        self, InvalidDateRange, QueryContext, QueryResult, ResultTooLarge, ValidatedQuery,
        query_work_items,
    },
};
use mcbtodo_vault::Vault;
use serde_json::{Value, json};

const AT: &str = "2026-11-24T15:30:00Z";
const GROUPED: &str = include_str!("../../../tests/fixtures/workitem-query/grouped.json");

fn fixture() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/workitem-query/vault"
    ))
}

fn load() -> Vault {
    Vault::load(fixture(), chrono_tz::Asia::Shanghai).unwrap()
}

fn clock(tz: Tz, at: &str) -> QueryContext {
    QueryContext::new(tz, at.parse::<DateTime<Utc>>().unwrap()).unwrap()
}

fn grouped_ids(page: &Value) -> Value {
    Value::Array(
        page["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| {
                Value::Array(
                    group["rows"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|row| row["id"].clone())
                        .collect(),
                )
            })
            .collect(),
    )
}

#[test]
fn presets_and_custom_grouping_match_fixture() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../tests/fixtures/workitem-query/cases.json"
    ))
    .unwrap();
    for case in cases {
        let name = case["query"].as_str().unwrap();
        let tz = case["timezone"].as_str().unwrap().parse().unwrap();
        let at = case["as_of"].as_str().unwrap();
        let query = if name == "grouped" {
            ValidatedQuery::from_json(GROUPED).unwrap()
        } else {
            work_query::parse(Some(name), None).unwrap()
        };
        let page = VaultQueries::new(fixture(), tz)
            .query_work_items(&query, clock(tz, at))
            .unwrap();
        let page: Value = serde_json::from_slice(page.json()).unwrap();
        assert_eq!(grouped_ids(&page), case["groups"], "{case}");
        assert_eq!(page["timezone"], case["timezone"]);
        assert_eq!(page["as_of"], case["as_of"]);
        assert_eq!(page["has_more"], name == "grouped");
        if name == "grouped" {
            assert_eq!(
                page["groups"][0]["key"],
                json!({"by":"project", "value":id(100)})
            );
            assert_eq!(
                page["groups"][1]["key"],
                json!({"by":"project", "value":null})
            );
        }
    }
}

fn id(n: u8) -> String {
    format!("46000000-0000-4000-8000-{n:012x}")
}

fn run(vault: &Vault, filter: Value, modifiers: Value) -> Value {
    let mut input = json!({"version":1,"filter":filter});
    input
        .as_object_mut()
        .unwrap()
        .extend(modifiers.as_object().unwrap().clone());
    let query = ValidatedQuery::from_json(&input.to_string()).unwrap();
    let page = query_work_items(vault, &query, clock(chrono_tz::Asia::Shanghai, AT)).unwrap();
    serde_json::from_slice(page.json()).unwrap()
}

#[test]
fn phase_one_fields_and_missing_values_are_preserved() {
    let vault = load();
    let page = run(&vault, json!({"op":"tag","value":"研究"}), json!({}));
    assert_eq!(grouped_ids(&page), json!([[id(1), id(11)]]));
    for (row, source, parent) in [
        (0, "legacy_task", Value::Null),
        (1, "native", json!(id(16))),
    ] {
        let row = &page["groups"][0]["rows"][row];
        assert_eq!(row["source"], source);
        assert_eq!(row["parent_id"], parent);
        assert_eq!(row["project_id"], id(100));
        assert_eq!(row["priority"], "normal");
        assert_eq!(row["estimated_minutes"], Value::Null);
        assert_eq!(row["planned_start"], Value::Null);
        assert_eq!(
            row["revision"],
            vault
                .revision(row["id"].as_str().unwrap().parse().unwrap())
                .unwrap()
                .digest()
        );
    }
    let waiting = work_query::parse(Some("waiting"), None).unwrap();
    let page = query_work_items(&vault, &waiting, clock(chrono_tz::Asia::Shanghai, AT)).unwrap();
    let page: Value = serde_json::from_slice(page.json()).unwrap();
    let blocked = &page["groups"][0]["rows"][0];
    assert_eq!(blocked["source"], "legacy_work_unit");
    assert_eq!(blocked["status"], "in_progress");
    assert_eq!(blocked["readiness"]["prerequisite_ids"], json!([id(5)]));
    assert_eq!(blocked["estimated_minutes"], 25);
    assert_eq!(page["groups"][0]["rows"][1]["status"], "waiting_review");

    let due = |op| json!({"op":"due","test":{"op":op}});
    let query = run(&vault, due("unset"), json!({}));
    assert!(
        query["groups"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["deadline"].is_null())
    );
    let negated = run(
        &vault,
        json!({"op":"not","arg":{"op":"due","test":{"op":"on","value":"today"}}}),
        json!({}),
    );
    assert!(
        negated["groups"][0]["rows"].as_array().unwrap().len()
            > query["groups"][0]["rows"].as_array().unwrap().len()
    );
    let descending = run(
        &vault,
        json!({"op":"state","value":"open"}),
        json!({"sort":[{"by":"estimate","direction":"desc"}],"limit":3}),
    );
    assert_eq!(grouped_ids(&descending), json!([[id(10), id(2), id(1)]]));
    let parent = run(
        &vault,
        json!({"op":"parent","test":{"op":"is","value":id(1)}}),
        json!({}),
    );
    assert_eq!(grouped_ids(&parent), json!([[id(2), id(5), id(13)]]));
    let nonexistent = run(
        &vault,
        json!({"op":"project","test":{"op":"is","value":id(201)}}),
        json!({}),
    );
    assert_eq!(nonexistent["groups"], json!([]));
}

#[test]
fn invalid_and_oversized_queries_are_rejected() {
    for bad in [
        r#"{"version":2}"#,
        r#"{"version":1,"version":1}"#,
        r#"{"version":1,"group_by":null}"#,
        r#"{"version":1,"filter":null}"#,
        r#"{"version":1,"foo":3}"#,
        r#"{"version":1,"filter":{"op":"all","op":"all"}}"#,
        r#"{"version":1,"filter":{"op":"all","extra":true}}"#,
        r#"{"version":1,"filter":{"op":"tag","value":"a","value":"b"}}"#,
        r#"{"version":1,"filter":{"op":"due","test":{"op":"after_now"}}}"#,
        r#"{"version":1,"filter":{"op":"due","test":{"op":"set","extra":0}}}"#,
        r#"{"version":1,"filter":{"op":"due","test":{"op":"on","value":"2026-02-29"}}}"#,
        r#"{"version":1,"filter":{"op":"or","args":[]}}"#,
        r#"{"version":1,"sort":[{"by":"due","direction":"asc"},{"by":"due","direction":"desc"}]}"#,
        r#"{"version":1,"limit":201}"#,
        r#"{"version":1,"limit":0}"#,
    ] {
        assert!(ValidatedQuery::from_json(bad).is_err(), "accepted {bad}");
    }
    let mut nested = json!({"op":"all"});
    for _ in 0..8 {
        nested = json!({"op":"not","arg":nested});
    }
    assert!(ValidatedQuery::from_json(&json!({"version":1,"filter":nested}).to_string()).is_err());
    let all = json!({"op":"all"});
    let wide = json!({"op":"and","args":vec![json!({"op":"and","args":vec![all; 16]}); 4]});
    assert!(ValidatedQuery::from_json(&json!({"version":1,"filter":wide}).to_string()).is_err());
    assert!(ValidatedQuery::from_json(&" ".repeat(work_query::MAX_QUERY_BYTES + 1)).is_err());
    for (from, through) in [("2026-11-25", "today"), ("2024-11-24", "today")] {
        let input = json!({"version":1,"filter":{"op":"due","test":{"op":"between_inclusive","from":from,"through":through}}});
        let query = ValidatedQuery::from_json(&input.to_string()).unwrap();
        let error = query_work_items(&load(), &query, clock(chrono_tz::Asia::Shanghai, AT))
            .err()
            .unwrap();
        assert!(error.is::<InvalidDateRange>());
    }
}

#[test]
fn text_search_is_literal_bounded_and_stably_ordered() {
    let temp = tempfile::tempdir().unwrap();
    let items = temp.path().join("work-items");
    fs::create_dir(&items).unwrap();
    for (n, title, tags) in [
        (3, "CAFÉ [a.b]", "[alpha, beta]"),
        (2, "CAFÉ [a.b]", "[]"),
        (1, "CAFE\u{301} [axb]", "[ALPHA  BETA]"),
    ] {
        fs::write(
            items.join(format!("{}.md", id(n))),
            format!(
                "---\nschema: mcbtodo.work-item/v2\nid: {}\ntags: {tags}\n---\n# {title}\n\nBodyonly\n",
                id(n)
            ),
        )
        .unwrap();
    }
    let tz = chrono_tz::UTC;
    let vault = VaultQueries::new(temp.path(), tz);
    for (text, expected) in [
        ("  café  ", json!([[id(2), id(3)]])),
        ("cafe\u{301}", json!([[id(1)]])),
        ("[a.b]", json!([[id(2), id(3)]])),
        ("alpha  beta", json!([[id(1)]])),
        ("alpha beta", json!([])),
        ("Bodyonly", json!([])),
    ] {
        let query = ValidatedQuery::search(text).unwrap();
        let from_ast = ValidatedQuery::from_json(&query.to_json().unwrap()).unwrap();
        for query in [query, from_ast] {
            let page = vault.query_work_items(&query, clock(tz, AT)).unwrap();
            assert_eq!(
                grouped_ids(&serde_json::from_slice(page.json()).unwrap()),
                expected,
                "{text}"
            );
        }
    }
    assert!(ValidatedQuery::search(&"é".repeat(64)).is_ok());
    for invalid in ["", "  ", "alpha\nbeta", &"é".repeat(65)] {
        assert!(ValidatedQuery::search(invalid).is_err());
        let ast = json!({"version":1,"filter":{"op":"text","value":invalid}});
        assert!(ValidatedQuery::from_json(&ast.to_string()).is_err());
    }
}

#[test]
fn dst_fold_compares_instants_and_result_budget_is_atomic() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("work-items")).unwrap();
    for (n, offset) in [(2, "-04:00"), (1, "-05:00")] {
        fs::write(temp.path().join(format!("work-items/{}.md", id(n))), format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {}\ndeadline:\n  kind: date_time\n  value: '2026-11-01T01:30:00{offset}'\n  timezone: America/New_York\n---\n\n# Fold {n}\n", id(n)
        )).unwrap();
    }
    let zone = chrono_tz::America::New_York;
    let cx = clock(zone, "2026-11-01T01:30:00-05:00");
    let query = |preset| {
        VaultQueries::new(temp.path(), zone)
            .query_work_items(&ValidatedQuery::preset(preset), cx)
            .unwrap()
            .into_result()
            .unwrap()
    };
    let ids = |page: QueryResult| {
        page.groups
            .into_iter()
            .flat_map(|g| g.rows.into_iter().map(|row| row.id.to_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(query(work_query::Preset::Today)), [id(2), id(1)]);
    assert_eq!(ids(query(work_query::Preset::Overdue)), [id(2)]);

    fs::write(
        temp.path().join(format!("work-items/{}.md", id(3))),
        format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {}\n---\n\n# {}\n",
            id(3),
            "X".repeat(work_query::MAX_RESULT_BYTES)
        ),
    )
    .unwrap();
    let reader = VaultQueries::new(temp.path(), zone);
    let query = ValidatedQuery::from_json(r#"{"version":1}"#).unwrap();
    let error = reader.query_work_items(&query, cx).err().unwrap();
    assert!(error.is::<ResultTooLarge>());
    let narrowed = ValidatedQuery::from_json(r#"{"version":1,"limit":1}"#).unwrap();
    let page = reader
        .query_work_items(&narrowed, cx)
        .unwrap()
        .into_result()
        .unwrap();
    assert!(page.has_more);
    assert_eq!(ids(page), [id(1)]);
}
