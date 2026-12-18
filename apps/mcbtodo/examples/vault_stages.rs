//! Run `vault_stages 5 live` or `vault_stages 5 snapshot` in release mode.
//! Each trial mutates only a fresh scratch copy. External edits, revision
//! selection, graph draft review, response hashing and reference checks are
//! outside both timers. The write timer includes application persistence.
//! watch_ns measures an independent reload and reminder projection after the
//! query. It is excluded from total_ns and does not simulate debounce.
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use chrono_tz::Asia::Shanghai;
use mcbtodo_application::{
    MerosWorkUnitGraph, UnitDraft, VaultCommands, WorkUnitGraphDraft, project_work_unit_graph,
    work_unit_completion_context,
};
use mcbtodo_domain::{Id, WorkUnitStatus, time::Deadline};
use mcbtodo_protocol::{Response, wire};
use mcbtodo_vault::{Revision, Vault, VaultStore, projection};
use serde_json::json;
use sha2::{Digest, Sha256};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let trials = args.next().unwrap_or_else(|| "5".into()).parse::<usize>()?;
    let mode = args.next().unwrap_or_else(|| "live".into());
    ensure!(
        trials > 0 && matches!(mode.as_str(), "live" | "snapshot") && args.next().is_none(),
        "usage: vault_stages [positive trial count] [live|snapshot]"
    );
    for i in 0..trials {
        for (name, extra) in [
            ("demo", 0),
            ("rust-os", 0),
            ("synthetic-128", 126),
            ("synthetic-1024", 1022),
        ] {
            trial(&mode, name, extra, i)?;
        }
    }
    Ok(())
}

fn copy_dir(source: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn unit(i: usize, task: &str, dependency: &str) -> String {
    format!(
        "---\nschema: mcbtodo.work-unit/v1\nid: 31000000-0000-4000-8000-{i:012}\nproject_id: 10000000-0000-4000-8000-000000000001\nparent_task_id: {task}\nstatus: todo\npriority: normal\ndepends_on: [{dependency}]\n---\n# Generated {i}\n"
    )
}

fn trial(mode: &str, name: &str, extra: usize, trial: usize) -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path();
    let (fixture, project, second, task) = if name == "rust-os" {
        (
            "vault",
            "rust-os",
            "mapping.md",
            "20000000-0000-4000-8000-000000000001",
        )
    } else {
        (
            "projection-vault",
            "demo",
            "implement.md",
            "02051d37-d7d9-4331-88f5-ce38a1a36f05",
        )
    };
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(fixture);
    copy_dir(&input, root)?;
    projection::initialize_vault_id(root)?;
    let units = root.join("projects").join(project).join("units");
    let first_id = "30000000-0000-4000-8000-000000000001";
    let added = |i| units.join(format!("generated-{i}.md"));
    for i in 1..=extra {
        let parent = if i <= 2 {
            first_id.to_string()
        } else {
            format!("31000000-0000-4000-8000-{:012}", i / 2)
        };
        fs::write(added(i), unit(i, task, &parent))?;
    }
    let service = if mode == "snapshot" {
        MerosWorkUnitGraph::snapshot()?
    } else {
        MerosWorkUnitGraph::new()?
    };
    let mut run = Trial {
        watched: None,
        mode,
        name,
        trial,
        root,
        service,
    };
    run.measure("cold", 0, 0)?;
    run.measure("unchanged", 0, 0)?;
    let first = units.join("read-spec.md");
    let original = fs::read_to_string(&first)?;
    let notes = format!("{original}\nAdditional notes.\n");
    fs::write(&first, &notes)?;
    run.measure("body", 1, 0)?;
    let title = notes.replacen("# ", "# Revised ", 1);
    fs::write(&first, &title)?;
    run.measure("title", 1, 0)?;
    let status = title.replace("status: completed", "status: todo");
    ensure!(status != title);
    fs::write(&first, &status)?;
    run.measure("status", 1, 0)?;
    let second = units.join(second);
    let original = fs::read_to_string(&second)?;
    let priority = original
        .replace("priority: urgent", "priority: low")
        .replace("priority: high", "priority: low");
    ensure!(original != priority);
    fs::write(&second, &priority)?;
    run.measure("priority", 1, 0)?;
    let removed = priority.replace(&format!("[{first_id}]"), "[]");
    ensure!(removed != priority);
    fs::write(&second, &removed)?;
    run.measure("edge_remove", 1, 0)?;
    fs::rename(&first, units.join("renamed.md"))?;
    run.measure("move", 1, 0)?;
    fs::write(added(0), unit(0, task, first_id))?;
    run.measure("add", 1, 0)?;
    fs::remove_file(added(0))?;
    let mut vault = run.measure("delete", 1, 0)?;
    if extra > 0 {
        let batch = (extra + 2) / 10;
        for i in 1..=batch {
            let file = added(i);
            let old = fs::read_to_string(&file)?;
            fs::write(file, old.replace("status: todo", "status: completed"))?;
        }
        vault = run.measure("batch", batch, 0)?;
    }
    run.application_writes(vault, Id::parse_str(first_id)?, Id::parse_str(task)?)
}

struct Trial<'a> {
    watched: Option<Vault>,
    mode: &'a str,
    name: &'a str,
    trial: usize,
    root: &'a Path,
    service: MerosWorkUnitGraph,
}

impl Trial<'_> {
    fn measure(&mut self, case: &str, changed: usize, write_ns: u64) -> Result<Vault> {
        let start = Instant::now();
        let (query, timings) = self.service.query_profiled(self.root, Shanghai)?;
        let encode = Instant::now();
        let mut bytes = Vec::new();
        wire::write_work_unit_graph(&mut bytes, query.graph.nodes)?;
        let wire_ns = encode.elapsed().as_nanos() as u64;
        let query_ns = start.elapsed().as_nanos() as u64;
        let total_ns = write_ns + query_ns;
        let timings = timings.context("unexpected Vault fallback")?;
        // A separate validation after a simulated watch notification. Exclude
        // notification delivery and debounce. Do not charge it to the query.
        let watch = Instant::now();
        let watch_stages = if self.mode == "live"
            && let Some(prior) = &mut self.watched
        {
            Some(prior.refresh_local(self.root, Shanghai)?)
        } else {
            self.watched = Some(Vault::load(self.root, Shanghai)?);
            None
        };
        let watched = self.watched.as_ref().unwrap();
        let reminders = mcbtodo_application::project_reminders(watched);
        let watch_ns = nanos(watch);
        let vault = Vault::load(self.root, Shanghai)?;
        ensure!(watched.has_same_documents(&vault));
        ensure!(project_work_unit_graph(watched) == project_work_unit_graph(&vault));
        ensure!(reminders == mcbtodo_application::project_reminders(&vault));
        let expected = project_work_unit_graph(&vault);
        let mut rest = bytes.as_slice();
        let mut frames = 0;
        let mut items = Vec::new();
        loop {
            let Response::WorkUnitGraph { items: page, more } = wire::read(&mut rest)? else {
                anyhow::bail!("expected WorkUnitGraph frame")
            };
            items.extend(page);
            frames += 1;
            if !more {
                break;
            }
        }
        ensure!(rest.is_empty());
        ensure!(
            items == expected.nodes,
            "parity failed {} {} {case}",
            self.mode,
            self.name
        );
        if self.mode == "live" {
            ensure!(timings.records_bytes == 0 && timings.manifest_bytes == 0);
            match case {
                "app_deadline" | "app_edge_add" | "app_complete" => {
                    ensure!(timings.committed == 1 && timings.external == 0);
                    ensure!(
                        timings.vault.scans == 1
                            && timings.vault.parsed + timings.vault.reused_edits == 1
                            && timings.writes.parsed == 0
                    );
                }
                "app_noop" | "app_complete_retry" => {
                    ensure!(
                        timings.publications == 0 && timings.vault.parsed == 0 && !query.updated
                    );
                }
                "app_then_external" | "external_then_app" => {
                    ensure!(timings.committed == 1 && timings.external == 1);
                }
                "app_graph_add" => {
                    ensure!(
                        timings.publications == 1 && timings.committed == 2 && timings.mapped == 2
                    );
                }
                "status" => ensure!(
                    timings.external == 1 && timings.mapped == 1 && timings.vault.scans == 2
                ),
                _ => {}
            }
        }
        let edges: usize = items.iter().map(|n| n.prerequisites.len()).sum();
        println!(
            "{}",
            json!({
                "mode": self.mode, "trial": self.trial, "fixture": self.name, "case": case,
                "nodes": items.len(), "edges": edges, "changed": changed,
                "generation": query.generation, "updated": query.updated, "rebuilt": query.rebuilt,
                "write_ns": write_ns, "query_ns": query_ns, "total_ns": total_ns, "wire_ns": wire_ns,
                "wire_sha256": format!("{:x}", Sha256::digest(&bytes)),
                "watch_ns": watch_ns, "watch_stages": watch_stages, "wire_bytes": bytes.len(), "frames": frames, "stages": timings
            })
        );
        Ok(vault)
    }

    fn application_writes(&mut self, mut vault: Vault, first: Id, task_id: Id) -> Result<()> {
        let commands = self.service.commands(self.root, Shanghai);
        let second = Id::parse_str("30000000-0000-4000-8000-000000000002")?;
        let deadline = Some(Deadline::Date {
            value: "2026-12-18".parse()?,
        });

        let revision = observed(&vault, first)?;
        let start = Instant::now();
        commands.set_deadline(first, deadline, revision)?;
        vault = self.measure("app_deadline", 1, nanos(start))?;
        ensure!(vault.deadline(first) == Some(deadline));

        let revision = observed(&vault, first)?;
        let start = Instant::now();
        commands.set_deadline(first, deadline, revision)?;
        let unchanged = self.measure("app_noop", 0, nanos(start))?;
        ensure!(vault.has_same_documents(&unchanged));
        vault = unchanged;

        let revision = observed(&vault, second)?;
        let prerequisites = vec![first];
        let start = Instant::now();
        commands.set_work_unit_dependencies(second, prerequisites, revision)?;
        vault = self.measure("app_edge_add", 1, nanos(start))?;
        ensure!(vault.task_graph().blocked(second));

        let context = work_unit_completion_context(&vault, first).context("missing first unit")?;
        let digest = context.revision().digest();
        let start = Instant::now();
        commands.complete_work_unit(context, &[], |_, _| Ok(()))?;
        vault = self.measure("app_complete", 1, nanos(start))?;
        ensure!(
            vault
                .work_unit(first)
                .context("missing completed unit")?
                .data
                .status
                == WorkUnitStatus::Completed
        );
        ensure!(!vault.task_graph().blocked(second));
        let store = VaultStore::new(self.root, Shanghai);
        let events = store.work_unit_completion_export_page(0)?;
        ensure!(
            events.len() == 1
                && events[0].event.work_unit_id == first
                && events[0].observed_revision == digest
        );

        let context =
            work_unit_completion_context(&vault, first).context("missing completed unit")?;
        let start = Instant::now();
        commands.complete_work_unit(context, &[], |_, _| Ok(()))?;
        let unchanged = self.measure("app_complete_retry", 0, nanos(start))?;
        ensure!(vault.has_same_documents(&unchanged));
        vault = unchanged;
        ensure!(store.work_unit_completion_export_page(0)? == events);

        let a = observed(&vault, first)?;
        let b = observed(&vault, second)?;
        let start = Instant::now();
        commands.set_deadline(first, None, a)?;
        commands.set_deadline(second, None, b)?;
        vault = self.measure("app_two_writes", 2, nanos(start))?;
        ensure!(
            [first, second]
                .iter()
                .all(|&id| vault.deadline(id) == Some(None))
        );

        // Change a different document without the writer lock. Both orderings
        // must expose the external edit even if an application receipt is fresh.
        let revision = observed(&vault, first)?;
        let start = Instant::now();
        commands.set_deadline(first, deadline, revision)?;
        let write_ns = nanos(start);
        edit_title(&vault, second)?;
        vault = self.measure("app_then_external", 2, write_ns)?;
        ensure!(vault.deadline(first) == Some(deadline));

        let revision = observed(&vault, second)?;
        edit_title(&vault, first)?;
        let start = Instant::now();
        commands.set_deadline(second, deadline, revision)?;
        vault = self.measure("external_then_app", 2, nanos(start))?;
        ensure!(vault.deadline(second) == Some(deadline));

        self.publish_graph(&commands, &vault, first, task_id)?;
        ensure!(store.work_unit_completion_export_page(0)? == events);
        Ok(())
    }

    fn publish_graph(
        &mut self,
        commands: &VaultCommands,
        vault: &Vault,
        first: Id,
        task_id: Id,
    ) -> Result<()> {
        let added = [
            Id::parse_str("32000000-0000-4000-8000-000000000001")?,
            Id::parse_str("32000000-0000-4000-8000-000000000002")?,
        ];
        let draft = WorkUnitGraphDraft {
            task_id,
            units: added
                .into_iter()
                .zip([first, added[0]])
                .map(|(id, dependency)| UnitDraft {
                    id,
                    title: format!("Batch {id}"),
                    body: String::new(),
                    depends_on: vec![dependency],
                    estimated_minutes: None,
                })
                .collect(),
        };
        let diff = draft.preview(vault)?;
        let revision = observed(vault, task_id)?;
        let related = [
            (first, observed(vault, first)?),
            (diff.project_id, observed(vault, diff.project_id)?),
        ]
        .into();
        let start = Instant::now();
        let ids = commands.apply_work_unit_graph_diff(&draft, diff, revision, related)?;
        let vault = self.measure("app_graph_add", 2, nanos(start))?;
        ensure!(
            ids == added
                && !vault.task_graph().blocked(added[0])
                && vault.task_graph().blocked(added[1])
        );
        Ok(())
    }
}

fn nanos(start: Instant) -> u64 {
    start.elapsed().as_nanos() as u64
}

fn observed(vault: &Vault, id: Id) -> Result<Revision> {
    vault
        .revision(id)
        .cloned()
        .context("missing target revision")
}

fn edit_title(vault: &Vault, id: Id) -> Result<()> {
    let path = vault.source(id).context("missing edited unit")?;
    let source = fs::read_to_string(path)?;
    let edited = source.replacen("# ", "# External ", 1);
    ensure!(edited != source);
    fs::write(path, edited)?;
    Ok(())
}
