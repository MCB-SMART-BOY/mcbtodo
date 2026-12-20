//! End-to-end IPC latency, with Linux process read calls as a separate signal.
//! Counts include socket/config reads. Vault-only counters live in the application bench.
use crate::smoke::Daemon;
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{DailyQuery, DailyResult, Edit, Request, Response, request};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const ID: &str = "70000000-0000-4000-8000-000000000001";

fn reads(pid: u32) -> Result<u64> {
    Ok(fs::read_to_string(format!("/proc/{pid}/io"))?
        .lines()
        .find_map(|s| s.strip_prefix("syscr: "))
        .context("missing syscr")?
        .parse()?)
}

pub(crate) fn run(bin: &Path, units: usize, samples: usize, managed: bool) -> Result<()> {
    let home = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let docs = paths.vault_root().join("projects/test");
    fs::create_dir_all(docs.join("tasks"))?;
    fs::create_dir(docs.join("units"))?;
    let project = "71000000-0000-4000-8000-000000000001";
    let task = "72000000-0000-4000-8000-000000000001";
    fs::write(
        docs.join("project.md"),
        format!("---\nschema: mcbtodo.project/v1\nid: {project}\n---\n# Project\n"),
    )?;
    fs::write(
        docs.join("tasks/t.md"),
        format!("---\nschema: mcbtodo.task/v1\nid: {task}\nproject_id: {project}\n---\n# Task\n"),
    )?;
    for i in 1..=units {
        let due = if i == 1 {
            "deadline: {kind: date, value: 2027-02-05}\n"
        } else {
            ""
        };
        fs::write(
            docs.join(format!("units/{i}.md")),
            format!(
                "---\nschema: mcbtodo.work-unit/v1\nid: 70000000-0000-4000-8000-{i:012}\nproject_id: {project}\nparent_task_id: {task}\nstatus: todo\n{due}---\n# Unit {i}\n"
            ),
        )?;
    }
    let mut cmd = Command::new(bin.join("mcbtodo"));
    cmd.arg("serve");
    if managed {
        cmd.arg("--managed-writes");
    }
    let mut daemon = Daemon(
        cmd.current_dir(home.path())
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()?,
    );
    let pid = daemon.0.id();
    let socket = paths.socket_path();
    let start = Instant::now();
    while !socket.exists() {
        ensure!(
            daemon.0.try_wait()?.is_none() && start.elapsed() < Duration::from_secs(30),
            "startup failed"
        );
        thread::sleep(Duration::from_millis(10));
    }
    ensure!(matches!(
        request(&socket, Request::Status)?,
        Response::Status(_)
    ));
    let date: NaiveDate = "2027-02-05".parse()?;
    let path = docs.join("units/1.md");
    let pair = |sample, case: &str, day: NaiveDate, title: &str, reverse: bool| -> Result<()> {
        for calendar in [reverse, !reverse] {
            let query = if calendar {
                Request::CalendarStream {
                    start: day,
                    through: day,
                    timezone: "UTC".into(),
                }
            } else {
                Request::Daily {
                    query: DailyQuery::Today { date: Some(day) },
                    limit: 10,
                    offset: 0,
                    version: None,
                }
            };
            let before = reads(pid)?;
            let now = Instant::now();
            let reply = request(&socket, query)?;
            let ns = now.elapsed().as_nanos();
            let calls = reads(pid)? - before;
            let items = match reply {
                Response::Calendar { items } if calendar => items,
                Response::Daily(page) if !calendar => {
                    let DailyResult::Today {
                        items,
                        date: reported,
                    } = page.data
                    else {
                        anyhow::bail!("wrong page")
                    };
                    ensure!(reported == day && page.total as usize == items.len());
                    items
                }
                other => anyhow::bail!("unexpected {case} response {other:?}"),
            };
            ensure!(
                if date == day {
                    items.len() == 1 && items[0].id.to_string() == ID && items[0].title == title
                } else {
                    items.is_empty()
                },
                "{case} stale response {items:?}"
            );
            let query = if calendar { "calendar" } else { "today" };
            println!(
                "{}",
                serde_json::json!({ "units":units,"managed":managed,"sample":sample,"case":case,"query":query,"first":calendar==reverse,"ns":ns,"syscr":calls })
            );
        }
        Ok(())
    };
    let mut title = "Unit 1".to_owned();
    pair(0, "attach", date, &title, false)?;
    let mut watchers = 0;
    for fd in fs::read_dir(format!("/proc/{pid}/fd"))? {
        if fs::read_link(fd?.path()).is_ok_and(|p| p == Path::new("anon_inode:inotify")) {
            watchers += 1;
        }
    }
    eprintln!("daemon inotify descriptors after attach = {watchers}");
    for sample in 1..=samples {
        let reverse = sample % 2 == 1;
        pair(sample, "warm", date, &title, reverse)?;
        let next = format!("Internal {sample}");
        let before = reads(pid)?;
        let now = Instant::now();
        let response = request(
            &socket,
            Request::Edit {
                edit: Edit::Rename {
                    target: ID.into(),
                    revision: None,
                    title: next.clone(),
                },
            },
        )?;
        let ns = now.elapsed().as_nanos();
        let calls = reads(pid)? - before;
        ensure!(
            matches!(&response,Response::Edited(r) if r.title==next),
            "write {response:?}"
        );
        println!(
            "{}",
            serde_json::json!({"units":units,"managed":managed,"sample":sample,"case":"write","ns":ns,"syscr":calls})
        );
        pair(sample, "committed", date, &next, reverse)?;
        let text = fs::read_to_string(&path)?;
        ensure!(text.contains(&next));
        title = format!("External {sample}");
        fs::write(&path, text.replace(&next, &title))?;
        pair(sample, "external", date, &title, reverse)?;
        pair(
            sample,
            "midnight",
            date.succ_opt().unwrap(),
            &title,
            reverse,
        )?;
        pair(sample, "return", date, &title, !reverse)?;
    }
    daemon.stop()
}
