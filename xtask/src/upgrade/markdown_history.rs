//! Exercise historical Markdown writers against a candidate, using only generated homes.
use super::{Cli, command, create_home};
use crate::{engineering::digest, smoke::Daemon};
use anyhow::{Context, Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::{fs::FileTypeExt, net::UnixStream},
    path::{Path, PathBuf},
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

const PROJECT: &str = "11111111-1111-4111-8111-111111111111";
const TASK: &str = "22222222-2222-4222-8222-222222222222";
const ALPHA: &str = "33333333-3333-4333-8333-333333333333";
const BETA: &str = "44444444-4444-4444-8444-444444444444";
const ITEM: &str = "55555555-5555-4555-8555-555555555555";
const WORKFLOW: &str = r#"schema: mcbtodo.workflow/v1
id: history-report
name: History report
entry: report
nodes:
  report: {kind: action, action: report.create}
edges: []
literals:
  - {to: {node: report, port: summary}, value: "Synthetic history"}
"#;

#[derive(clap::Args)]
pub(crate) struct Options {
    /// Trusted historical mcbtodo executable. Repeat for each release.
    #[arg(long, required = true)]
    baseline: Vec<PathBuf>,
    /// Trusted candidate mcbtodo executable.
    #[arg(long)]
    candidate: PathBuf,
    /// Also exercise WorkItems, plans and undo on releases with daily commands.
    /// This runs the trusted adjacent mcbtodo-daemon on split-binary releases.
    #[arg(long)]
    daily: bool,
}

impl Options {
    pub(crate) fn run(&self, root: &Path) -> Result<()> {
        let candidate = root.join(&self.candidate).canonicalize()?;
        let hash = digest(&candidate)?;
        println!("Markdown reader sha256={hash}");
        for file in &self.baseline {
            let dir = tempfile::Builder::new().prefix("md-").tempdir()?;
            let home = dir.path().join("live");
            create_home(&home)?;
            let old = Cli {
                home: &home,
                bin: root.join(file).canonicalize()?,
            };
            let writer_hash = digest(&old.bin)?;
            ensure!(writer_hash != hash, "identical writer and reader");
            let version = old.execute(&["--version"])?;
            println!("writer {version} sha256={writer_hash}");
            exercise(dir.path(), &old, &candidate, self.daily)
                .with_context(|| format!("checking {version} at {}", file.display()))?;
        }
        Ok(())
    }
}

fn text(path: &Path) -> Result<&str> {
    path.to_str().context("generated path must be UTF-8")
}

fn paths(cli: &Cli<'_>) -> WorkspacePaths {
    WorkspacePaths::from_home(cli.home.to_owned())
}

type Files = BTreeMap<PathBuf, String>;

// Only regular files from this exercise. Never copy the stopped service's socket.
// Keep the same absolute home for the working copy: pre-backup plans can be path-bound.
fn inventory(root: &Path, copy: Option<&Path>) -> Result<Files> {
    let mut files = Files::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(dir) = pending.pop() {
        if let Some(to) = copy {
            create_home(&to.join(&dir))?;
        }
        for entry in fs::read_dir(root.join(&dir))? {
            let entry = entry?;
            let rel = dir.join(entry.file_name());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push(rel);
            } else if kind.is_file() {
                if let Some(to) = copy {
                    fs::copy(entry.path(), to.join(&rel))?;
                }
                files.insert(rel, digest(&entry.path())?);
            } else {
                ensure!(
                    kind.is_socket() && rel == Path::new(".mcbtodo/state/mcbtodo-daemon.sock"),
                    "unexpected file in generated home"
                );
            }
        }
    }
    ensure!(!files.is_empty(), "empty test home or backup");
    Ok(files)
}

fn documents(cli: &Cli<'_>) -> Result<Files> {
    let mut files = inventory(&paths(cli).vault_root(), None)?;
    files.retain(|file, _| file.extension().is_some_and(|ext| ext == "md"));
    Ok(files)
}

fn unit(cli: &Cli<'_>, id: &str) -> PathBuf {
    paths(cli)
        .vault_root()
        .join(format!("projects/history/units/{id}.md"))
}

fn supports(cli: &Cli<'_>, action: &str) -> Result<bool> {
    let help = command(cli.home, &cli.bin)
        .args([action, "--help"])
        .output()?;
    ensure!(
        help.status.success()
            || (help.status.code() == Some(2)
                && String::from_utf8_lossy(&help.stderr).contains("unrecognized subcommand")),
        "failed to identify support for {action}"
    );
    Ok(help.status.success())
}

fn reject(cli: &Cli<'_>, args: &[&str], reason: &str) -> Result<()> {
    let out = command(cli.home, &cli.bin).args(args).output()?;
    ensure!(
        out.status.code() == Some(1) && String::from_utf8_lossy(&out.stderr).contains(reason),
        "expected {args:?} to be rejected for {reason}: {out:?}"
    );
    Ok(())
}

fn serve(cli: &Cli<'_>, split: bool) -> Result<Daemon> {
    let mut process = if split {
        command(cli.home, &cli.bin.with_file_name("mcbtodo-daemon"))
    } else {
        let mut cmd = command(cli.home, &cli.bin);
        cmd.arg("serve");
        cmd
    };
    let mut owner = Daemon(process.stdout(Stdio::null()).spawn()?);
    let start = Instant::now();
    let socket = paths(cli).socket_path();
    while UnixStream::connect(&socket).is_err() {
        ensure!(owner.0.try_wait()?.is_none(), "Markdown service exited");
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "service did not start, use a short TMPDIR"
        );
        thread::sleep(Duration::from_millis(20));
    }
    Ok(owner)
}

struct Daily {
    draft: Value,
    undo: Value,
}

impl Daily {
    fn seed(old: &Cli<'_>) -> Result<Self> {
        let mut owner = serve(old, !supports(old, "serve")?)?;
        old.execute(&[
            "vault",
            "create-work-item",
            "--id",
            ITEM,
            "--title",
            "Gamma",
            "--body",
            "Native **item**",
        ])?;
        old.execute(&["due", BETA, "2031-03-19", "--json"])?;
        let undo = old.json(&["undo", BETA, "--preview", "--json"])?;
        let draft = old.json(&["plan", "draft", "--due", BETA, "2031-03-20", "--json"])?;
        ensure!(
            draft["id"].is_string()
                && draft["rows"][0]["id"] == BETA
                && undo["undo"]["proof"].is_string()
        );
        owner.stop()?;
        Ok(Self { draft, undo })
    }

    fn verify(&self, reader: &Cli<'_>) -> Result<()> {
        let mut owner = serve(reader, false)?;
        let id = self.draft["id"]
            .as_str()
            .context("missing draft identity")?;
        let plan = reader.json(&["plan", "show", id, "--json"])?;
        let undo = reader.json(&["undo", BETA, "--preview", "--json"])?;
        let work = reader.json(&["show", BETA, "--json"])?;
        ensure!(
            plan["id"] == id && plan["status"] == "draft" && plan["rows"] == self.draft["rows"],
            "restored plan lost its original changes"
        );
        ensure!(
            undo["id"] == BETA
                && undo["revision"] == self.undo["revision"]
                && undo["undo"] == self.undo["undo"],
            "single-item undo changed"
        );
        ensure!(
            work["data"]["item"]["blocked"] == false
                && work["data"]["prerequisites"][0]["id"] == ALPHA,
            "completed predecessor did not unlock its dependent"
        );
        owner.stop()
    }
}

struct History {
    docs: Files,
    graph: String,
    workflow: String,
    first: Value,
    daily: Option<Daily>,
    view: Option<String>,
}

impl History {
    fn seed(old: &Cli<'_>, daily: bool) -> Result<Self> {
        old.execute(&["init"])?;
        old.execute(&[
            "vault",
            "create-project",
            "--slug",
            "history",
            "--title",
            "History",
            "--id",
            PROJECT,
        ])?;
        old.execute(&[
            "vault",
            "capture",
            "--project",
            PROJECT,
            "--id",
            TASK,
            "--title",
            "Task",
            "--body",
            "Preserve **Markdown**.\n\n第二段。",
            "--tag",
            "history",
        ])?;
        for (id, title) in [(ALPHA, "Alpha"), (BETA, "Beta")] {
            let mut args = vec![
                "vault",
                "create-work-unit",
                "--project",
                PROJECT,
                "--task",
                TASK,
                "--id",
                id,
                "--title",
                title,
                "--estimated-minutes",
                "45",
            ];
            if id == BETA {
                args.extend(["--depends-on", ALPHA]);
            }
            old.execute(&args)?;
        }
        old.execute(&[
            "vault",
            "create-time-block",
            "--unit",
            BETA,
            "--timezone",
            "UTC",
            "--start",
            "2031-03-18T09:00:00Z",
            "--end",
            "2031-03-18T09:45:00Z",
        ])?;
        let graph = paths(old).vault_root().join("history.yaml");
        fs::write(&graph, WORKFLOW)?;
        let workflow = old.execute(&["workflow", "publish", text(&graph)?])?;
        ensure!(workflow.len() == 64);
        let before = digest(&unit(old, ALPHA))?;
        ensure!(
            old.execute(&["vault", "complete", "--unit", BETA]).is_err(),
            "old writer accepted a blocked completion"
        );
        old.execute(&["vault", "complete", "--unit", ALPHA])?;
        let event = old.json(&["vault", "completion-events"])?;
        ensure!(
            event["event_id"].is_string()
                && event["work_unit_id"] == ALPHA
                && event["project_id"] == PROJECT
                && event["parent_task_id"] == TASK
        );
        // The genuine first writer only exposed the event, before cursor export
        // and per-device attribution were introduced.
        let first = if old
            .execute(&["vault", "completion-events", "--help"])?
            .contains("--after")
        {
            let row = old.json(&["vault", "completion-events", "--after", "0"])?;
            ensure!(
                row["event"] == event && row["sequence"] == 1 && row["observed_revision"] == before
            );
            row
        } else {
            json!({"sequence":1,"observed_revision":before,"event":event})
        };
        let view = if supports(old, "saved-view")? {
            old.execute(&[
                "saved-view",
                "create",
                "history",
                "--name",
                "History",
                "--preset",
                "next",
            ])?;
            Some(digest(&paths(old).saved_views_path())?)
        } else {
            None
        };
        let daily = (daily && supports(old, "plan")?)
            .then(|| Daily::seed(old))
            .transpose()?;
        let graph = old.execute(&["graph"])?;
        let docs = documents(old)?;
        ensure!(docs.len() == 4 + usize::from(daily.is_some()) && graph.contains(" --> "));
        Ok(Self {
            docs,
            graph,
            workflow,
            first,
            daily,
            view,
        })
    }

    fn verify(&self, reader: &Cli<'_>, complete_home: bool) -> Result<()> {
        reader.execute(&["validate"])?;
        let coverage = reader.json(&["vault", "coverage", "--json"])?;
        ensure!(coverage["complete"] == true && coverage["document_count"] == self.docs.len());
        ensure!(
            documents(reader)? == self.docs,
            "Markdown bytes or paths changed"
        );
        ensure!(
            reader.execute(&["graph"])? == self.graph,
            "dependency graph changed"
        );
        ensure!(
            reader.execute(&["workflow", "revisions"])? == self.workflow
                && fs::read_to_string(paths(reader).vault_root().join("history.yaml"))? == WORKFLOW,
            "published workflow changed"
        );
        ensure!(
            reader.json(&["vault", "completion-events", "--after", "0"])? == self.first,
            "historical event or its origin changed"
        );
        let view = paths(reader).saved_views_path();
        if complete_home {
            if let Some(expected) = &self.view {
                ensure!(digest(&view)? == *expected, "saved view changed");
            }
        } else {
            ensure!(!view.try_exists()?, "unexpected saved view in a v1 backup");
        }
        Ok(())
    }

    fn continue_work(&self, reader: &Cli<'_>) -> Result<Value> {
        let before = digest(&unit(reader, BETA))?;
        // Simulate a lost reply. A new process repeats the completion.
        for _ in 0..2 {
            reader.execute(&["vault", "complete", "--unit", BETA])?;
        }
        let next = reader.json(&["vault", "completion-events", "--after", "1"])?;
        ensure!(
            next["sequence"] == 2
                && next["observed_revision"] == before
                && next["event"]["work_unit_id"] == BETA
                && next["event"]["event_id"].is_string()
                && next["event"]["event_id"] != self.first["event"]["event_id"]
                && next["origin_device_id"].is_string()
                && next["origin_device_id"] != self.first["origin_device_id"],
            "expected one fresh completion from the receiving installation"
        );
        Ok(next)
    }
}

fn upgrade(reader: &Cli<'_>) -> Result<Value> {
    let vault = paths(reader).vault_root();
    let before = inventory(&vault, None)?;
    let preview = reader.json(&["vault", "upgrade-completions"])?;
    ensure!(
        inventory(&vault, None)? == before,
        "preview changed source bytes"
    );
    let source = preview["source_version"]
        .as_u64()
        .context("no journal version")?;
    let needed = preview["requires_upgrade"]
        .as_bool()
        .context("missing upgrade decision")?;
    ensure!(
        (1..=3).contains(&source) && preview["target_version"] == 3 && preview["applied"] == false
    );
    if needed {
        reject(
            reader,
            &["vault", "completion-events"],
            "upgrade-completions",
        )?;
    }
    let apply = || reader.json(&["vault", "upgrade-completions", "--apply"]);
    let applied = apply()?;
    ensure!(
        applied["source_version"] == source
            && applied["target_version"] == 3
            && applied["requires_upgrade"] == needed
            && applied["applied"] == needed
    );
    let current = inventory(&vault, None)?;
    ensure!(
        apply()?
            == json!({"source_version":3,"target_version":3,"requires_upgrade":false,"applied":false})
            && inventory(&vault, None)? == current,
        "repeated upgrade changed the journal"
    );
    Ok(applied)
}

fn roundtrip(reader: &Cli<'_>, backup: &Path, target: &Path) -> Result<()> {
    let source = text(backup)?;
    let home = text(target)?;
    reader.execute(&["backup", source])?;
    ensure!(backup.join("mcbtodo-backup-v2.json").is_file());
    let before = inventory(backup, None)?;
    reader.execute(&["backup", "--verify", source])?;
    reader.execute(&["restore", source, home])?;
    ensure!(
        WorkspacePaths::from_home(target.to_owned())
            .automation_hold_path()
            .is_file(),
        "restored automation was not paused"
    );
    let installed = inventory(target, None)?;
    reject(reader, &["restore", source, home], "must be empty")?;
    ensure!(
        inventory(target, None)? == installed,
        "repeated restore overwrote the target"
    );
    ensure!(
        inventory(backup, None)? == before,
        "backup contents changed"
    );
    Ok(())
}

fn exercise(dir: &Path, old: &Cli<'_>, new: &Path, daily: bool) -> Result<()> {
    let history = History::seed(old, daily)?;
    let old_package = dir.join("archive");
    let archive = text(&old_package)?;
    old.execute(&["backup", archive])?;
    let legacy = old_package.join("mcbtodo-backup-v1.json").is_file();
    ensure!(legacy != old_package.join("mcbtodo-backup-v2.json").is_file());
    let backup_bytes = inventory(&old_package, None)?;
    let saved = dir.join("original");
    fs::rename(old.home, &saved)?;
    let original = inventory(&saved, Some(old.home))?;
    ensure!(
        inventory(old.home, None)? == original,
        "incomplete cold copy"
    );
    let reader = Cli {
        home: old.home,
        bin: new.to_owned(),
    };

    // Check a backup-only recovery separately. v1 never included plans,
    // single-item undo or saved views and must be restored by its own release.
    let recovered = dir.join("recovered");
    let recovery = ["restore", archive, text(&recovered)?];
    let recorded = Cli {
        home: &recovered,
        bin: new.to_owned(),
    };
    if legacy {
        reject(&reader, &["backup", "--verify", archive], "backup manifest")?;
        reject(&reader, &recovery, "backup manifest")?;
        ensure!(
            !recovered.try_exists()?,
            "failed restore created the target"
        );
        old.execute(&recovery)?;
        let state = paths(&recorded).state_dir();
        ensure!(!state.join("day-plans").try_exists()? && !state.join("daily-undo").try_exists()?);
        upgrade(&recorded)?;
        let imported = dir.join("imported");
        roundtrip(&recorded, &dir.join("repacked"), &imported)?;
        history.verify(
            &Cli {
                home: &imported,
                bin: new.to_owned(),
            },
            false,
        )?;
    } else {
        reader.execute(&["backup", "--verify", archive])?;
        reader.execute(&recovery)?;
        if let Some(state) = &history.daily {
            state.verify(&recorded)?;
        }
    }
    history.verify(&recorded, !legacy)?;
    ensure!(
        backup_bytes == inventory(&old_package, None)?,
        "old backup changed"
    );

    // Preserve all device-side bindings by upgrading a stopped, complete
    // clone at its original path before exporting the portable snapshot.
    let transition = upgrade(&reader)?;
    history.verify(&reader, true)?;
    let target = dir.join("restored");
    roundtrip(&reader, &dir.join("fresh"), &target)?;
    let restored = Cli {
        home: &target,
        bin: new.to_owned(),
    };
    history.verify(&restored, true)?;
    if let Some(state) = &history.daily {
        state.verify(&restored)?;
    }
    let second = history.continue_work(&restored)?;
    let again = dir.join("again");
    roundtrip(&restored, &dir.join("updated"), &again)?;
    let final_home = Cli {
        home: &again,
        bin: new.to_owned(),
    };
    let data = final_home.execute(&["vault", "completion-events", "--after", "0"])?;
    let events = data
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        events == [history.first, second] && documents(&final_home)? == documents(&restored)?,
        "history changed after second handoff"
    );
    ensure!(
        inventory(&saved, None)? == original,
        "historical source was modified"
    );
    println!(
        "verified journal={transition} backup=v{} documents={} daily={} view={} events=2",
        if legacy { 1 } else { 2 },
        history.docs.len(),
        history.daily.is_some(),
        history.view.is_some()
    );
    Ok(())
}
