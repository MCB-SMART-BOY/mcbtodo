//! Is batching worthwhile on a durable chain? Timers cover the real CLI pipeline
//! and the first subsequent read. Seeding, warm-up and assertions are excluded.
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader},
};

use serde_json::json;

use super::*;

const COUNT: usize = 1024;
const SHOW: &[&str] = &["show", "--stdin", "--summary", "--ids"];
const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
const TASK: &str = "20000000-0000-4000-8000-000000000001";

fn seed(ws: &Workspace) -> Result<Vec<String>> {
    // Deliberately scramble identities relative to dependency order.
    let units: Vec<_> = (0..COUNT)
        .map(|i| format!("30000000-0000-4000-8000-{:012}", i * 509 % COUNT))
        .collect();
    let root = ws.paths.vault_root().join("projects/bench");
    fs::create_dir_all(root.join("tasks"))?;
    fs::create_dir(root.join("units"))?;
    let write = |path: &str, kind: &str, id: &str, fields: &str| {
        fs::write(
            root.join(path),
            format!("---\nschema: mcbtodo.{kind}/v1\nid: {id}\n{fields}---\n\n# {id}\n"),
        )
    };
    write("project.md", "project", PROJECT, "")?;
    write(
        &format!("tasks/{TASK}.md"),
        "task",
        TASK,
        &format!("project_id: {PROJECT}\n"),
    )?;
    let mut previous = "";
    for id in &units {
        write(
            &format!("units/{id}.md"),
            "work-unit",
            id,
            &format!(
                "project_id: {PROJECT}\nparent_task_id: {TASK}\nstatus: todo\ndepends_on: [{previous}]\n"
            ),
        )?;
        previous = id;
    }
    Ok(units)
}

// Direct OS pipes. Check the producer's status as well as every consumer's.
fn pipeline(ws: &Workspace, batch: bool, input: &str) -> Result<String> {
    let mut show = Daemon(
        ws.command("mcbtodo")
            .args(SHOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let stdout = show.0.stdout.take().context("show stdout")?;
    // 64 IDs at most. Even the full input fits in a single PIPE_BUF.
    show.0
        .stdin
        .take()
        .context("show stdin")?
        .write_all(input.as_bytes())?;
    let output = if batch {
        let done = ws
            .command("mcbtodo")
            .args(["done", "--stdin", "--json"])
            .stdin(stdout)
            .output()?;
        ensure!(
            done.status.success(),
            "done --stdin failed: {}",
            String::from_utf8_lossy(&done.stderr)
        );
        String::from_utf8(done.stdout)?
    } else {
        let mut lines = String::new();
        for line in BufReader::new(stdout).lines() {
            lines.push_str(&ws.cli(&["done", &line?, "--json"])?);
        }
        lines
    };
    ensure!(show.0.wait()?.success(), "upstream mcbtodo show failed");
    Ok(output)
}

fn verify(ws: &Workspace, batch: bool, output: &str, chain: &[String]) -> Result<()> {
    let (next, targets) = chain.split_last().context("missing successor")?;
    let receipts = rows(output)?;
    ensure!(
        receipts.len() == if batch { 1 } else { targets.len() },
        "receipt count"
    );
    let items = if batch {
        let r = &receipts[0];
        ensure!(
            r["schema"] == "mcb.done_batch/v1"
                && r.get("projection_warning").is_some_and(|w| w.is_null())
                && ids(&r["unlocked"])? == [next],
            "wrong batch unlock"
        );
        // Batch input is reversed, receipts retain first-input order.
        list(&r["items"])?.iter().rev().collect::<Vec<_>>()
    } else {
        for (i, r) in receipts.iter().enumerate() {
            ensure!(
                r["schema"] == "mcb.done/v1"
                    && r.get("projection_warning").is_some_and(|w| w.is_null())
                    && r["completed"] == true
                    && ids(&r["unlocked"])? == [&chain[i + 1]],
                "wrong serial unlock at {i}"
            );
        }
        receipts.iter().collect()
    };
    let events = ws.events()?;
    let pages = rows(&ws.input(&["show", "--stdin", "--json"], Some(&targets.join("\n")))?)?;
    check_committed_results(targets, &items, &events, &pages)
}

fn check_committed_results(
    targets: &[String],
    items: &[&Value],
    events: &[Value],
    pages: &[Value],
) -> Result<()> {
    ensure!(
        [events.len(), items.len(), pages.len()] == [targets.len(); 3],
        "missing or duplicate results"
    );
    let mut seen = BTreeSet::new();
    let mut cursor = 0;
    for (index, id) in targets.iter().enumerate() {
        let (receipt, row, page) = (items[index], &events[index], &pages[index]);
        let event = &row["event"];
        let sequence = row["sequence"].as_u64().context("sequence")?;
        ensure!(
            sequence > cursor
                && text(&row["origin_device_id"])? == text(&events[0]["origin_device_id"])?,
            "event ordering or origin"
        );
        cursor = sequence;
        ensure!(
            receipt["id"] == *id
                && event["work_unit_id"] == *id
                && event["previous_status"] == "todo"
                && event["event_id"] == receipt["event_id"]
                && seen.insert(text(&event["event_id"])?),
            "wrong completion at {index}"
        );
        ensure!(
            page["schema"] == "mcb.daily/v1"
                && page["data"]["item"]["id"] == *id
                && page["data"]["item"]["status"] == "completed"
                && text(&page["data"]["revision"])? == text(&receipt["revision"])?,
            "wrong post-commit view at {index}"
        );
    }
    Ok(())
}

#[derive(Clone, Copy, serde::Serialize)]
struct Sample {
    pipeline_ms: f64,
    next_ms: f64,
}

fn measure(ws: &Workspace, size: usize, batch: bool) -> Result<Sample> {
    ws.cli(&["init"])?;
    let units = seed(ws)?;
    let _daemon = ws.start()?;
    ensure!(ws.cli(&["next", "--ids"])?.trim() == units[0], "chain head");
    let mut targets = units[..size].to_vec();
    if batch {
        targets.reverse();
    }
    let input = targets.join("\n") + "\n";
    ensure!(
        ws.input(SHOW, Some(&input))? == input,
        "show changed IDs or order"
    );

    let start = Instant::now();
    let result = pipeline(ws, batch, &input)?;
    let end = Instant::now();
    let next = ws.cli(&["next", "--ids"])?;
    let read = Instant::now();

    ensure!(
        next.trim() == units[size],
        "wrong first read after completion"
    );
    verify(ws, batch, &result, &units[..=size])?;
    Ok(Sample {
        pipeline_ms: (end - start).as_secs_f64() * 1000.,
        next_ms: (read - end).as_secs_f64() * 1000.,
    })
}

fn median(run: &[Sample], field: fn(&Sample) -> f64) -> f64 {
    let mut sorted: Vec<_> = run.iter().map(field).collect();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.
}

pub(crate) fn done_batch(bin_dir: &Path, rounds: usize, sizes: &[usize]) -> Result<()> {
    ensure!(
        rounds > 0 && !sizes.is_empty() && sizes.iter().all(|n| (1..=64).contains(n)),
        "use positive rounds and sizes from 1 to 64"
    );
    let parent = std::env::temp_dir();
    let fs_type = format!("{:#x}", rustix::fs::statfs(&parent)?.f_type as u32);
    for &size in sizes {
        let mut runs = [Vec::new(), Vec::new()];
        for round in 1..=rounds {
            for batch in [round % 2 == 0, round % 2 != 0] {
                let home = private_dir(&parent)?;
                let ws = Workspace::new(bin_dir, home.path())?;
                let value = measure(&ws, size, batch)?;
                runs[usize::from(batch)].push(value);
                println!(
                    "{}",
                    json!({"statfs_type":fs_type,"size":size,"round":round,"mode":if batch{"batch"}else{"serial"},
                    "pipeline_ms":value.pipeline_ms,"next_ms":value.next_ms})
                );
            }
        }
        let [serial, batch] = runs.map(|samples| Sample {
            pipeline_ms: median(&samples, |s| s.pipeline_ms),
            next_ms: median(&samples, |s| s.next_ms),
        });
        ensure!(batch.pipeline_ms > 0., "timer failed to measure batch");
        println!(
            "{}",
            json!({"statfs_type":fs_type,"size":size,"rounds":rounds,"median":{"serial":serial,"batch":batch},
            "speedup":serial.pipeline_ms / batch.pipeline_ms})
        );
    }
    Ok(())
}

#[test]
fn batch_oracle_detects_duplicate_effects_missing_rows_and_stale_views() -> Result<()> {
    let targets = ["a".to_owned(), "b".to_owned()];
    let mut items = Vec::new();
    let mut events = Vec::new();
    let mut pages = Vec::new();
    for (i, id) in targets.iter().enumerate() {
        items.push(json!({"id":id, "event_id":id,"revision":"new"}));
        events.push(json!({"sequence":i+1,"origin_device_id":"origin",
            "event":{"event_id":id,"work_unit_id":id,"previous_status":"todo"}}));
        pages.push(json!({"schema":"mcb.daily/v1","data":{"revision":"new",
            "item":{"id":id,"status":"completed"}}}));
    }
    let check = |items: &[Value], events: &[Value], pages: &[Value]| {
        check_committed_results(&targets, &items.iter().collect::<Vec<_>>(), events, pages)
    };
    check(&items, &events, &pages)?;
    assert!(check(&items, &events[..1], &pages).is_err());
    let mut stale = pages.clone();
    stale[1]["data"]["revision"] = json!("old");
    assert!(check(&items, &events, &stale).is_err());
    // Even if the receipt and the journal agree on the wrong event ID, reject reuse.
    events[1]["event"]["event_id"] = json!("a");
    items[1]["event_id"] = json!("a");
    assert!(check(&items, &events, &pages).is_err());
    Ok(())
}
