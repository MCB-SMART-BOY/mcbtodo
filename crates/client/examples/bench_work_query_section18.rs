//! Run via `cargo xtask bench work-query`. Synthetic four-item blocks, fixed clock.
//! Snapshot construction excludes generation, process startup and OS cache eviction.
//! Each query checks the same ordered page across application, IPC and actual CLI.
use std::{env, path::Path, process::Command, time::Instant};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use chrono_tz::UTC;
use mcbtodo_application::work_query::{self, QueryContext, query_work_items};
use mcbtodo_client::daemon_client;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_vault::Vault;
use serde_json::{Value, json};

const AS_OF: &str = "2027-02-05T02:00:00Z";
const SEARCH: &str = r#"{"version":1,"filter":{"op":"text","value":"needle"},"sort":[{"by":"title","direction":"asc"}],"limit":50}"#;

fn check_page(page: &Value, name: &str, units: usize) -> Result<usize> {
    // Derive expected membership and order directly from the fixture distribution,
    // independently of the production predicate evaluator and sort implementation.
    let indices: Vec<_> = match name {
        "today" => (0..units).step_by(4).collect(),
        "overdue" => (1..units).step_by(4).collect(),
        "waiting" => (2..units).step_by(4).collect(),
        "completed" => (3..units).step_by(4).collect(),
        "next" => (1..units).step_by(4).chain((0..units).step_by(4)).collect(),
        "search" => (0..units).step_by(7).filter(|i| i % 4 != 2).collect(),
        _ => anyhow::bail!("unknown query {name}"),
    };
    let groups = page["groups"].as_array().context("expected groups")?;
    ensure!(
        groups.len() == 1 && groups[0]["key"].is_null(),
        "unexpected grouping for {name}"
    );
    let rows = groups[0]["rows"].as_array().context("expected rows")?;
    ensure!(
        page["timezone"] == "UTC" && page["as_of"] == AS_OF,
        "wrong query clock for {name}"
    );
    ensure!(
        rows.len() == indices.len().min(50) && page["has_more"] == (indices.len() > 50),
        "wrong result count or truncation for {name}"
    );
    for (row, i) in rows.iter().zip(indices) {
        ensure!(
            row["id"] == format!("71000000-0000-4000-8000-{i:012}")
                && row["title"] == format!("Work {i:06}"),
            "unexpected {name} order at item {i}"
        );
    }
    Ok(rows.len())
}

fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [cli, home, units, samples] = args.as_slice() else {
        anyhow::bail!("use cargo xtask bench work-query");
    };
    let (units, samples): (usize, usize) = (units.parse()?, samples.parse()?);
    ensure!(
        (8..=100_000).contains(&units) && samples > 0,
        "invalid sample configuration"
    );
    let paths = WorkspacePaths::from_home(Path::new(home).to_owned());
    let as_of: DateTime<Utc> = AS_OF.parse()?;
    let context = QueryContext::new(UTC, as_of)?;
    let mut queries = Vec::new();
    for name in ["today", "overdue", "next", "waiting", "completed", "search"] {
        let (preset, spec) = if name == "search" {
            (None, Some(SEARCH))
        } else {
            (Some(name), None)
        };
        queries.push((name, preset, spec, work_query::parse(preset, spec)?));
    }
    let mut references = Vec::<(Value, usize)>::new();
    for sample in 0..=samples {
        let started = Instant::now();
        let vault = Vault::load(&paths.vault_root(), UTC)?;
        let build = started.elapsed().as_nanos();
        ensure!(
            vault.work_item_query_rows().count() == units,
            "unexpected work item count"
        );
        let mut observations =
            vec![json!({"kind":"snapshot","units":units,"sample":sample,"ns":build})];
        for (slot, (name, preset, spec, query)) in queries.iter().enumerate() {
            let started = Instant::now();
            let page = query_work_items(&vault, query, context)?;
            let warm = started.elapsed().as_nanos();
            let actual: Value = serde_json::from_slice(page.json())?;
            if sample == 0 {
                let rows = check_page(&actual, name, units)?;
                references.push((actual.clone(), rows));
            }
            let (expected, rows) = &references[slot];
            ensure!(&actual == expected, "snapshot mismatch for {name}");
            let started = Instant::now();
            let reply = daemon_client::query_work_items(&paths, UTC, as_of, *preset, *spec)?;
            let ipc = started.elapsed().as_nanos();
            ensure!(
                &serde_json::to_value(reply)? == expected,
                "IPC mismatch for {name}"
            );
            let mut cmd = Command::new(cli);
            cmd.current_dir(home)
                .env_clear()
                .env("HOME", home)
                .env("TZ", "UTC")
                .env("PATH", "/usr/bin:/bin")
                .args([
                    "--timezone",
                    "UTC",
                    "query",
                    "--daemon",
                    "--as-of",
                    AS_OF,
                    "--json",
                ]);
            if let Some(preset) = preset {
                cmd.args(["--preset", preset]);
            } else {
                cmd.args(["--query-json", SEARCH]);
            }
            let started = Instant::now();
            let result = cmd.output()?;
            let cli = started.elapsed().as_nanos();
            ensure!(
                result.status.success(),
                "CLI failed for {name}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            ensure!(
                &serde_json::from_slice::<Value>(&result.stdout)? == expected,
                "CLI mismatch for {name}"
            );
            observations.push(json!({"kind":"query","query":name,"units":units,"sample":sample,"rows":rows,"has_more":expected["has_more"],"bytes":page.json().len(),"warm_ns":warm,"ipc_ns":ipc,"cli_ns":cli}));
        }
        // First round is an unreported warmup for all four boundaries.
        if sample != 0 {
            for observation in observations {
                println!("{observation}");
            }
        }
    }
    Ok(())
}
