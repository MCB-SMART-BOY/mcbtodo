//! Measure §18 WorkItem query performance across three boundaries:
//! 1. Index/snapshot build (`Vault::load`)
//! 2. Warm queries against one already-built `Vault` snapshot
//! 3. User-facing Daemon IPC queries (`daemon_client::query_work_items`, including socket + serialization)

use std::{env, path::PathBuf, time::Instant};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use mcbtodo_application::work_query::{self, QueryContext, query_work_items};
use mcbtodo_client::daemon_client;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_vault::Vault;
use serde_json::{Value, json};

const HARBOR_PROJECT_ID: &str = "2e12391d-28ea-5702-b331-378659871535";

struct HotQuery {
    name: &'static str,
    preset: Option<&'static str>,
    query_json: Option<&'static str>,
}

fn hot_queries() -> Vec<HotQuery> {
    vec![
        HotQuery {
            name: "preset_today",
            preset: Some("today"),
            query_json: None,
        },
        HotQuery {
            name: "preset_overdue",
            preset: Some("overdue"),
            query_json: None,
        },
        HotQuery {
            name: "preset_next",
            preset: Some("next"),
            query_json: None,
        },
        HotQuery {
            name: "preset_waiting",
            preset: Some("waiting"),
            query_json: None,
        },
        HotQuery {
            name: "preset_completed",
            preset: Some("completed"),
            query_json: None,
        },
        HotQuery {
            name: "project_harbor_open",
            preset: None,
            query_json: Some(
                r#"{"version":1,"filter":{"op":"and","args":[{"op":"state","value":"open"},{"op":"project","test":{"op":"is","value":"2e12391d-28ea-5702-b331-378659871535"}}]},"sort":[{"by":"due","direction":"asc"},{"by":"priority","direction":"desc"}],"group_by":"status","limit":50}"#,
            ),
        },
        HotQuery {
            name: "text_search_needle",
            preset: None,
            query_json: Some(
                r#"{"version":1,"filter":{"op":"text","value":"nwb-needle-07"},"sort":[{"by":"title","direction":"asc"}],"limit":50}"#,
            ),
        },
        HotQuery {
            name: "grouped_open_hot",
            preset: None,
            query_json: Some(
                r#"{"version":1,"filter":{"op":"state","value":"open"},"sort":[{"by":"due","direction":"asc"},{"by":"priority","direction":"desc"}],"group_by":"status","limit":50}"#,
            ),
        },
    ]
}

fn summarize(samples_ns: &[u128]) -> Value {
    let mut sorted = samples_ns.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    let median = (sorted[n / 2] + sorted[(n - 1) / 2]) as f64 / 2.0 / 1e6;
    let p95_idx = (n * 95).div_ceil(100).saturating_sub(1);
    let p95 = sorted[p95_idx] as f64 / 1e6;
    let max = sorted[n - 1] as f64 / 1e6;
    let min = sorted[0] as f64 / 1e6;
    json!({
        "samples": n,
        "min_ms": (min * 1000.0).round() / 1000.0,
        "p50_ms": (median * 1000.0).round() / 1000.0,
        "p95_ms": (p95 * 1000.0).round() / 1000.0,
        "max_ms": (max * 1000.0).round() / 1000.0,
    })
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 4 {
        bail!(
            "usage: bench_work_query_section18 VAULT_ROOT HOME_DIR TIMEZONE AS_OF [BUILD_SAMPLES] [WARM_SAMPLES] [IPC_SAMPLES]"
        );
    }
    let vault_root = PathBuf::from(&args[0]);
    let home_dir = PathBuf::from(&args[1]);
    let timezone: Tz = args[2].parse().map_err(anyhow::Error::msg)?;
    let as_of: DateTime<Utc> = args[3].parse().context("parsing as_of RFC3339")?;
    let build_samples: usize = args.get(4).map(|s| s.parse()).transpose()?.unwrap_or(20);
    let warm_samples: usize = args.get(5).map(|s| s.parse()).transpose()?.unwrap_or(100);
    let ipc_samples: usize = args.get(6).map(|s| s.parse()).transpose()?.unwrap_or(50);

    let context = QueryContext::new(timezone, as_of)?;
    let paths = WorkspacePaths::from_home(home_dir);

    // 1. Index / snapshot build cost (Vault::load)
    let build_warmups = 3usize;
    let mut build_ns = Vec::with_capacity(build_samples);
    let mut snapshot = None;
    for i in 0..(build_warmups + build_samples) {
        let started = Instant::now();
        let vault = Vault::load(&vault_root, timezone)?;
        let elapsed = started.elapsed().as_nanos();
        let warmup = i < build_warmups;
        if !warmup {
            build_ns.push(elapsed);
        }
        println!(
            "{}",
            json!({"kind": "index_build", "sample": i, "warmup": warmup, "ns": elapsed})
        );
        snapshot = Some(vault);
    }
    let vault = snapshot.context("missing loaded snapshot")?;
    let total_work_items = vault.work_item_query_rows().count();
    ensure!(
        total_work_items >= 10_000,
        "expected >= 10,000 WorkItems, got {total_work_items}"
    );
    println!(
        "{}",
        json!({
            "kind": "index_build_summary",
            "total_work_items": total_work_items,
            "harbor_project_id": HARBOR_PROJECT_ID,
            "stats": summarize(&build_ns),
        })
    );

    // 2 & 3. Warm snapshot queries + user-facing Daemon IPC queries
    let warm_warmups = 5usize;
    let ipc_warmups = 5usize;
    for hq in hot_queries() {
        let validated = work_query::parse(hq.preset, hq.query_json)?;
        let ref_page = query_work_items(&vault, &validated, context)?;
        let ref_bytes = ref_page.json().to_vec();
        let ref_val: Value = serde_json::from_slice(&ref_bytes)?;
        let result_rows: usize = ref_val["groups"]
            .as_array()
            .context("groups")?
            .iter()
            .map(|g| g["rows"].as_array().map_or(0, Vec::len))
            .sum();
        let has_more = ref_val["has_more"].as_bool().unwrap_or(false);
        ensure!(result_rows > 0, "hot query {} returned 0 rows", hq.name);

        println!(
            "{}",
            json!({"kind": "reference", "query": hq.name, "page_bytes": ref_bytes.len(), "page": ref_val})
        );

        // 2. Warm snapshot queries
        let mut warm_ns = Vec::with_capacity(warm_samples);
        for i in 0..(warm_warmups + warm_samples) {
            let started = Instant::now();
            let page = query_work_items(&vault, &validated, context)?;
            let elapsed = started.elapsed().as_nanos();
            ensure!(
                page.json() == ref_bytes.as_slice(),
                "warm mismatch on {}",
                hq.name
            );
            let warmup = i < warm_warmups;
            if !warmup {
                warm_ns.push(elapsed);
            }
            println!(
                "{}",
                json!({"kind": "warm_query", "query": hq.name, "sample": i, "warmup": warmup, "ns": elapsed})
            );
        }

        // 3. User-facing Daemon IPC queries
        let mut ipc_ns = Vec::with_capacity(ipc_samples);
        for i in 0..(ipc_warmups + ipc_samples) {
            let started = Instant::now();
            let result =
                daemon_client::query_work_items(&paths, timezone, as_of, hq.preset, hq.query_json)?;
            let elapsed = started.elapsed().as_nanos();
            let actual_val = serde_json::to_value(&result)?;
            ensure!(actual_val == ref_val, "IPC mismatch on {}", hq.name);
            let warmup = i < ipc_warmups;
            if !warmup {
                ipc_ns.push(elapsed);
            }
            println!(
                "{}",
                json!({"kind": "ipc_query", "query": hq.name, "sample": i, "warmup": warmup, "ns": elapsed})
            );
        }

        println!(
            "{}",
            json!({
                "kind": "query_summary",
                "query": hq.name,
                "result_rows": result_rows,
                "has_more": has_more,
                "page_bytes": ref_bytes.len(),
                "warm": summarize(&warm_ns),
                "ipc": summarize(&ipc_ns),
            })
        );
    }

    Ok(())
}
