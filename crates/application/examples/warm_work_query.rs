//! Measure the application read path after one validated snapshot load.

use std::{env, fs, path::Path, time::Instant};

use anyhow::{Context, Result, ensure};
use mcbtodo_application::work_query::{QueryContext, ValidatedQuery, query_work_items};
use mcbtodo_vault::Vault;
use serde_json::json;

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [root, query, timezone, as_of] = args.as_slice() else {
        anyhow::bail!("usage: warm_work_query VAULT QUERY_FILE TIMEZONE AS_OF");
    };
    let timezone = timezone.parse().map_err(anyhow::Error::msg)?;
    let context = QueryContext::new(timezone, as_of.parse()?)?;
    let query = ValidatedQuery::from_json(&fs::read_to_string(query)?)?;
    let started = Instant::now();
    let vault = Vault::load(Path::new(root), timezone)?;
    let load = started.elapsed();
    let rows = vault.work_item_query_rows().count();
    let reference = query_work_items(&vault, &query, context)?;
    let compact: serde_json::Value = serde_json::from_slice(reference.json())?;
    let result_groups = compact["groups"].as_array().context("result groups")?;
    ensure!(!result_groups.is_empty(), "benchmark needs matching rows");
    println!(
        "{}",
        json!({"kind":"snapshot", "rows":rows, "ns":load.as_nanos()})
    );
    println!("{}", json!({"kind":"reference", "page":compact}));
    for i in 0..105 {
        let started = Instant::now();
        let page = query_work_items(&vault, &query, context)?;
        let elapsed = started.elapsed();
        ensure!(
            page.json() == reference.json(),
            "sample {i} changed the result"
        );
        println!(
            "{}",
            json!({"kind":"warm_query", "sample":i, "warmup":i < 5, "ns":elapsed.as_nanos()})
        );
    }
    Ok(())
}
