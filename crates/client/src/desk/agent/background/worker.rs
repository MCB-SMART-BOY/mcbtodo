//! Linux process lifetime follows a kernel-held file lock. Never guess from a
//! PID, and never redispatch on restart. Results are journaled before commit.
mod journal;
use super::*;
use crate::desk::{RunUpdate, WriteStatus};
use chrono::Utc;
use mcbtodo_platform::{WorkspacePaths, private_file::read_private_file};
use std::{
    fs::{self, File, TryLockError},
    io::{Read, Write},
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const MAX_RESULT: usize = 8192;
const WORKER: &str = "--background-worker";

fn state(path: &Path) -> Result<Option<BackgroundState>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let lock = read_private_file(path)?;
    let busy = match lock.try_lock() {
        Ok(()) => false,
        Err(TryLockError::WouldBlock) => true,
        Err(e) => return Err(e.into()),
    };
    Ok(Some(if busy {
        let mut phase = String::new();
        read_private_file(&path.with_extension("phase"))?
            .take(32)
            .read_to_string(&mut phase)?;
        match phase.as_str() {
            "stopping" => BackgroundState::Stopping,
            "finishing" => BackgroundState::Finishing,
            "running" => BackgroundState::Running,
            _ => anyhow::bail!("无法识别进程状态"),
        }
    } else if path.with_extension("result").try_exists()? {
        BackgroundState::ResultSaved
    } else {
        BackgroundState::Interrupted
    }))
}

fn reserve(path: &Path) -> Result<File> {
    let file = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.try_lock()?;
    Ok(file)
}

fn cleanup(path: &Path) {
    for ext in ["result", "phase", "sent", "lock"] {
        let _ = fs::remove_file(path.with_extension(ext));
    }
}

fn bounded(mut text: String, limit: usize) -> String {
    const MARKER: &str = "…（超长回复，已截取）";
    if text.len() > limit {
        text.truncate(text.floor_char_boundary(limit - MARKER.len()));
        text.push_str(MARKER);
    }
    text
}

fn delivery(agent: &str, target: &str, text: String) -> String {
    let model = target
        .split(" · ")
        .find(|t| *t != "已有设置")
        .unwrap_or("原生模型");
    // The run already records the executor. Keep the optional display
    // label only when it fits without discarding any part of the reply.
    let mut label = format!("{agent} · {model}\n");
    if label.len() + text.len() > MAX_RESULT {
        return bounded(text, MAX_RESULT);
    }
    label.push_str(&text);
    label
}

impl BackgroundJob {
    fn spawn(
        &self,
        lease: File,
        desk: &Desk,
        lifetime: Option<&std::io::PipeWriter>,
    ) -> Result<()> {
        let bytes = serde_json::to_vec(self)?;
        ensure!(bytes.len() <= 256 * 1024, "任务过大");
        // The duplicate of this open file description in the child keeps the
        // lock even across immediate window exit. Nothing secret is in argv.
        let mut command = Command::new("/proc/self/exe");
        desk.bind_worker_login(&mut command)?;
        let retained = desk.retain_worker_login();
        let mut child = command
            .arg(WORKER)
            .stdin(Stdio::piped())
            .stdout(lease)
            .stderr(match lifetime {
                Some(writer) => Stdio::from(writer.try_clone()?),
                None => Stdio::null(),
            })
            .process_group(0)
            .spawn()?;
        let sent = child
            .stdin
            .take()
            .context("没有任务管道")?
            .write_all(&bytes);
        thread::spawn(move || {
            let _ = child.wait();
            drop(retained);
        });
        sent?;
        Ok(())
    }

    // Once the provider has returned, do not require another round trip
    // until the outcome is durable. Publication refreshes and reauthorizes.
    fn settle(
        &self,
        paths: &WorkspacePaths,
        path: &Path,
        output: Result<String>,
    ) -> Result<RunUpdate> {
        // Stop and publication must never both win, even if the response
        // races a click or we spend time rebasing a rejected result.
        let phase = path.with_extension("phase");
        let cancelled = match paths.compare_write_state(&phase, Some("running"), b"finishing") {
            Ok(()) => false,
            Err(_) if paths.read_state_file(&phase)? == "stopping" => true,
            Err(error) => return Err(error),
        };
        if cancelled {
            return Ok(RunUpdate::Stop {
                item: self.item,
                run: self.run,
                at: Utc::now(),
                reason: "用户停止了本轮。已发出的内容无法撤回，未自动重试。".into(),
            });
        }
        let (success, text) = match output {
            Ok(text) => (true, delivery(&self.agent, &self.target, text)),
            Err(error) => {
                // Never publish a raw provider/network error to other members.
                // Keep only a bounded diagnostic on the initiating device.
                let _ = paths.write_state_file(
                    &path.with_extension("error"),
                    bounded(format!("{error:#}"), 4096).as_bytes(),
                );
                (
                    false,
                    format!(
                        "{} 未返回可验收的结果。请检查模型服务、授权和工作是否变化。未自动重试。",
                        self.agent
                    ),
                )
            }
        };
        Ok(RunUpdate::Finish {
            item: self.item,
            run: self.run,
            at: Utc::now(),
            success,
            result: text,
        })
    }
}

impl Desk {
    /// Check the role before offering a background dispatch. A separate
    /// worker can authenticate a local owner or an ordinary member. A named
    /// management session cannot be delegated as an ordinary member.
    /// This does not replace the worker's own file and grant verification.
    pub fn verify_background_login(&self) -> Result<()> {
        ensure!(
            !(self.is_owner() && self.session_id().is_some()),
            "管理会话无法交给后台进程。请用有读写权限的普通成员会话重新打开。"
        );
        Ok(())
    }

    /// The frontend executable must call background_worker() for the hidden
    /// worker flag before opening any GUI resources.
    pub fn start_background(&mut self, jobs: &[BackgroundJob]) -> Result<()> {
        self.verify_background_login()?;
        ensure!(
            (1..=8).contains(&jobs.len()) && self.write_status() == WriteStatus::Ready,
            "请选择 1 至 8 项工作并先核对回执"
        );
        // Rebase only the reviewed batch before reservation. The SDK checks
        // each work snapshot, permissions and destination against this view.
        self.refresh()?;
        ensure!(
            self.write_status() == WriteStatus::Ready,
            "请先核对上次操作回执"
        );
        let paths = self.paths.as_ref().context("缺少设备目录")?;
        paths.prepare_state()?;
        let mut seen = std::collections::HashSet::new();
        let mut updates = Vec::new();
        for job in jobs {
            ensure!(job.instruction.len() <= 4096, "补充要求超过 4096 字节");
            let fresh = self.prepare_background(job.item)?;
            ensure!(
                seen.insert(job.item)
                    && job.vault == fresh.vault
                    && job.epoch == fresh.epoch
                    && job.root == fresh.root
                    && job.scope == fresh.scope
                    && job.user == fresh.user
                    && job.session == fresh.session
                    && job.rules == fresh.rules
                    && job.matches_preview(self)
                    && job.attachment == fresh.attachment
                    && job.agent == fresh.agent
                    && job.binding == fresh.binding
                    && job.target == fresh.target,
                "分工、模型或附件已变化，请重新核对"
            );
            job.payload(self)?;
            ensure!(serde_json::to_vec(job)?.len() <= 256 * 1024, "任务过大");
            updates.push(RunUpdate::Start {
                item: job.item,
                run: job.run,
                executor: Performer::Agent(job.agent.clone()),
                at: Utc::now(),
            });
        }
        // Claim the attached service before creating any execution records.
        let lifetime = if self.remote_address().is_some() {
            // A TLS service owns its own lifetime. Verify a worker can still
            // load this exact route before committing any start records.
            self.bind_worker_login(&mut Command::new("/proc/self/exe"))?;
            None
        } else {
            self.worker_lifetime(WORKER)?
        };
        // Reserve before the atomic begin, so even an interruption between
        // commit and spawn is visible. No worker exists on an unknown receipt.
        let mut reserved = Vec::new();
        let leases = jobs
            .iter()
            .map(|j| {
                let path = j.lock_path(self)?;
                let file = reserve(&path)?;
                reserved.push(path.clone());
                paths.compare_write_state(&path.with_extension("phase"), None, b"running")?;
                Ok(file)
            })
            .collect::<Result<Vec<_>>>();
        let leases = match leases.and_then(|locks| self.update_runs(updates).map(|_| locks)) {
            Ok(locks) => locks,
            Err(error) => {
                if self.write_status() == WriteStatus::Ready
                    && jobs.iter().all(|j| j.active(self).is_err())
                {
                    for path in reserved {
                        cleanup(&path);
                    }
                }
                return Err(error);
            }
        };
        ensure!(
            self.write_status() == WriteStatus::Ready,
            "开始记录未确认，未发送。请核对回执。"
        );
        for job in jobs {
            job.active(self)?;
        }
        let mut failures = 0;
        for (job, lease) in jobs.iter().zip(leases) {
            if job.spawn(lease, self, lifetime.as_ref()).is_err() {
                failures += 1;
            }
        }
        ensure!(
            failures == 0,
            "有 {failures} 项未确认启动，请逐项检查后台状态。"
        );
        Ok(())
    }

    /// Run only inside a newly spawned frontend process. A restarted client
    /// cannot turn a leftover journal into another external request.
    pub fn background_worker() -> Result<()> {
        if Self::reap_member_login()? {
            return Ok(());
        }
        let mut data = Vec::new();
        std::io::stdin()
            .take(256 * 1024 + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= 256 * 1024, "任务过大");
        let job: BackgroundJob = serde_json::from_slice(&data)?;
        let paths = WorkspacePaths::discover()?;
        let zone = job.zone.parse()?;
        let mut desk = if let Some(binding) = job.remote {
            let login = crate::desk::RemoteLogin::from_env()?.context("需要原远程凭证")?;
            let (_, root, epoch, _) = login.destination();
            ensure!(
                job.root.as_os_str().is_empty()
                    && login.access.remote_binding() == Some(binding)
                    && (root, epoch) == (job.vault, job.epoch)
                    && job.session == login.session_id(),
                "远程凭证或工作区已变化"
            );
            Self::calendar_remote(&paths, &login, zone, Some(job.date), Some(job.scope))?
        } else {
            Self::calendar(
                &paths,
                job.root.clone(),
                zone,
                Some(job.date),
                Some(job.scope),
            )?
        };
        desk.verify_member_launch()?;
        job.active(&desk)?;
        let path = job.lock_path(&desk)?;
        ensure!(
            matches!(
                state(&path)?,
                Some(BackgroundState::Running | BackgroundState::Stopping)
            ),
            "缺少任务锁"
        );
        paths.compare_write_state(&path.with_extension("sent"), None, b"1")?;
        let output = job.execute(&mut desk);
        let update = job.settle(&paths, &path, output)?;
        journal::stage(&paths, &path, &update)?;
        desk.publish_background(job.item, job.run, update, 5)?;
        cleanup(&path);
        Ok(())
    }

    pub(in crate::desk) fn publish_background(
        &mut self,
        item: Id,
        run: Id,
        update: RunUpdate,
        max_rebases: u8,
    ) -> Result<()> {
        ensure!(
            matches!(&update, RunUpdate::Finish{item:i,run:r,..} | RunUpdate::Stop{item:i,run:r,..} if (*i,*r)==(item,run)),
            "结果归属不符"
        );
        let owner = self.sdk_session()?.context;
        let original = self
            .view
            .rows
            .iter()
            .find(|r| r.item.id == item)
            .context("工作已移出当前视图")?
            .item
            .clone();
        for attempt in 0..=max_rebases {
            let prior = self.view.cursor.seq;
            self.refresh()?;
            self.own_job(item, run)?;
            ensure!(
                self.sdk_session()?.context == owner
                    && self.view.rows.iter().any(|r| r.item == original)
                    && (attempt == 0 || self.view.cursor.seq > prior),
                "工作或执行状态已变化，请核对后再补记"
            );
            ensure!(self.write_status() == WriteStatus::Ready, "请先核对回执");
            // Only a worker with an immutable, staged outcome may rebase
            // after an unrelated commit. Never repeat the external call.
            if let Err(e) = self.update_runs(vec![update.clone()]) {
                if attempt < max_rebases
                    && !self.write_cleanup_failed()
                    && e.downcast_ref::<crate::workspace::WorkspaceError>()
                        .is_some_and(|failure| {
                            failure.phase == crate::workspace::Phase::Rejected
                                && failure.reason == Some(crate::FailureReason::StaleVersion)
                        })
                    && self.write_status() == WriteStatus::Ready
                {
                    thread::sleep(Duration::from_millis(15 << attempt));
                    continue;
                }
                return Err(e);
            }
            ensure!(self.write_status() == WriteStatus::Ready, "请先核对回执");
            break;
        }
        Ok(())
    }

    fn own_job(&self, item: Id, run: Id) -> Result<PathBuf> {
        ensure!(
            self.can_write_work()
                && self
                    .view
                    .rows
                    .iter()
                    .find(|r| r.item.id == item && r.item.home == self.scope)
                    .and_then(|r| r.item.execution.runs.last())
                    .is_some_and(|r| r.id == run
                        && r.started_by == self.user_id()
                        && r.status == RunStatus::Running
                        && matches!(&r.executor, Performer::Agent(_))),
            "请以启动账号进入工作归属范围，核对本次执行"
        );
        self.job_path(item, run)
    }

    pub fn background_state(&self, item: Id, run: Id) -> Result<Option<BackgroundState>> {
        state(&self.own_job(item, run)?)
    }

    pub fn stop_background(&self, item: Id, run: Id) -> Result<()> {
        let path = self.own_job(item, run)?;
        ensure!(
            state(&path)? == Some(BackgroundState::Running),
            "进程状态已变，请查看结果"
        );
        self.paths
            .as_ref()
            .context("缺少设备目录")?
            .compare_write_state(&path.with_extension("phase"), Some("running"), b"stopping")
            .context("任务已在收尾，请核对最终结果")
    }

    /// Explicitly publish a saved result or acknowledge an interrupted run.
    /// This path contains no provider startup and never submits another turn.
    pub fn recover_background(
        &mut self,
        item: Id,
        run: Id,
        expected: BackgroundState,
    ) -> Result<()> {
        let path = self.own_job(item, run)?;
        ensure!(
            state(&path)? == Some(expected),
            "后台状态已变化，请重新核对"
        );
        let lock = read_private_file(&path)?;
        lock.try_lock()?;
        let paths = self.paths.as_ref().context("缺少设备目录")?;
        if !self
            .frontend
            .load(paths, self.sdk_session()?.context)?
            .is_empty()
        {
            self.restore_writes();
            anyhow::bail!("请先核对后台写入回执，尚未补记");
        }
        let update = match expected {
            BackgroundState::ResultSaved => journal::load(paths, &path)?,
            BackgroundState::Interrupted => RunUpdate::Stop {
                item,
                run,
                at: Utc::now(),
                reason: "后台进程中断。结束时间为人工确认时间，外部结果未知，未自动重发。".into(),
            },
            _ => anyhow::bail!("进程仍在运行"),
        };
        // A manual decision is single-use, even after a definite rejection.
        self.publish_background(item, run, update, 0)?;
        cleanup(&path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_lifetime_and_durable_result_are_distinct() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("job.lock");
        assert_eq!(state(&path)?, None);
        let file = reserve(&path)?;
        let child = file.try_clone()?;
        let mut phase = reserve(&path.with_extension("phase"))?;
        phase.write_all(b"running")?;
        drop(phase);
        assert!(reserve(&path).is_err());
        drop(file);
        assert_eq!(state(&path)?, Some(BackgroundState::Running));
        fs::write(path.with_extension("phase"), "stopping")?;
        assert_eq!(state(&path)?, Some(BackgroundState::Stopping));
        fs::write(path.with_extension("phase"), "finishing")?;
        assert_eq!(state(&path)?, Some(BackgroundState::Finishing));
        drop(child);
        assert_eq!(state(&path)?, Some(BackgroundState::Interrupted));
        fs::write(path.with_extension("result"), "done")?;
        assert_eq!(state(&path)?, Some(BackgroundState::ResultSaved));
        cleanup(&path);
        assert_eq!(state(&path)?, None);
        Ok(())
    }

    #[test]
    fn a_model_label_cannot_truncate_an_in_budget_reply() {
        let body = "汉字\n\"".repeat(1024);
        assert_eq!(body.len(), MAX_RESULT);
        assert!(delivery("agent", "已有设置 · model", body.clone()) == body);
        assert_eq!(
            delivery("agent", "已有设置 · model", "短回复".into()),
            "agent · model\n短回复"
        );
    }

    #[test]
    fn shared_summary_is_utf8_and_bounded() {
        let output = bounded("并行".repeat(5000), MAX_RESULT);
        assert!(output.ends_with("已截取）") && output.len() <= 8192);
    }

    #[test]
    #[ignore = "requires jq and Linux bubblewrap with unprivileged user namespaces"]
    fn background_json_uses_reviewed_payload_and_enforces_one_terminal_phase() -> Result<()> {
        use crate::desk::{Assignment, Execution, Run, agent::skills::tests::with_owner};
        use mcbtodo_domain::{
            WorkItemStatus,
            workspace::{WorkItem, service::Row},
        };
        with_owner(|desk, root| {
            let paths = desk.paths.clone().unwrap();
            let config = paths.config_path().with_file_name("shell-agents.toml");
            let setup = r#"[agents.summary]
program = "/usr/bin/jq"
args = ["-c", "{message: (.focus.title + .prompt)}"]
"#;
            fs::write(&config, setup)?;
            let dir = root.join(".agents/skills/review");
            fs::create_dir_all(&dir)?;
            fs::write(dir.join("SKILL.md"), "# selected-skill")?;
            let item = Id::new_v4();
            let executor = Performer::Agent("summary".into());
            let assignment = Assignment {
                executor: Some(executor.clone()),
                ..Default::default()
            };
            let user = desk.user_id();
            let row = Row {
                item: WorkItem {
                    id: item,
                    title: "job-title".into(),
                    home: desk.scope,
                    rev: 1,
                    status: WorkItemStatus::Todo,
                    due: None,
                    block: None,
                    inbox: false,
                    extra_blocks: vec![],
                    execution: Execution {
                        assignment: assignment.clone(),
                        assigned_by: Some(user),
                        runs: vec![],
                    },
                },
                ready: true,
                blocked_by: vec![],
                requires: vec![],
                dependents: vec![],
                outside_blockers: None,
                today: false,
                yesterday: false,
                overdue: false,
                unscheduled: true,
            };
            std::sync::Arc::make_mut(&mut desk.view).rows.push(row);
            let mut job = desk.prepare_background(item)?;
            job.set_instruction("explicit-request");
            job.set_skills(&desk.vault_skills()?);
            let mut changed = desk.clone();
            std::sync::Arc::make_mut(&mut changed.view).cursor.seq += 1;
            assert!(job.matches_preview(&changed));
            std::sync::Arc::make_mut(&mut changed.view).rows[0].item.rev += 1;
            assert!(!job.matches_preview(&changed));
            assert!(job.set_revising(desk, true).is_err());
            let returned = Run {
                id: Id::new_v4(),
                executor: executor.clone(),
                planned: None,
                assignment: assignment.clone(),
                assigned_by: user,
                started: Utc::now(),
                started_by: user,
                ended: Some(Utc::now()),
                ended_by: Some(user),
                status: RunStatus::Returned,
                result: "old-text".into(),
                feedback: "fix-this".into(),
                reviewed_by: Some(user),
                reviewed_with: Some(assignment.clone()),
                agent_delivery: None,
                review_assigned_by: Some(user),
            };
            std::sync::Arc::make_mut(&mut desk.view).rows[0]
                .item
                .execution
                .runs
                .push(returned);
            assert_eq!(job.returned_result(desk), Some(("old-text", "fix-this")));
            let plain = String::from_utf8(job.payload(desk)?)?;
            assert!(!plain.contains("old-text") && !plain.contains("fix-this"));
            job.set_revising(desk, true)?;
            let mut foreign = desk.clone();
            std::sync::Arc::make_mut(&mut foreign.view).rows[0]
                .item
                .execution
                .runs[0]
                .started_by = Id::new_v4();
            assert!(job.payload(&foreign).is_err());
            std::sync::Arc::make_mut(&mut foreign.view).rows[0]
                .item
                .execution
                .runs[0]
                .started_by = user;
            std::sync::Arc::make_mut(&mut foreign.view).rows[0]
                .item
                .execution
                .runs[0]
                .id = Id::new_v4();
            assert!(job.payload(&foreign).is_err());
            let mut fresh = job.clone();
            fresh.set_revising(desk, false)?;
            assert!(!String::from_utf8(fresh.payload(desk)?)?.contains("old-text"));
            let path = job.lock_path(desk)?;
            let _lease = reserve(&path)?;
            let phase = path.with_extension("phase");
            paths.compare_write_state(&phase, None, b"running")?;
            std::sync::Arc::make_mut(&mut desk.view).rows[0]
                .item
                .execution
                .runs
                .push(Run {
                    id: job.run,
                    executor,
                    planned: None,
                    assignment,
                    assigned_by: user,
                    started: Utc::now(),
                    started_by: user,
                    ended: None,
                    ended_by: None,
                    status: RunStatus::Running,
                    result: String::new(),
                    feedback: String::new(),
                    reviewed_by: None,
                    reviewed_with: None,
                    agent_delivery: None,
                    review_assigned_by: None,
                });
            fs::write(&config, setup.replace(".focus.title", ".prompt"))?;
            assert!(job.execute(desk).is_err());
            fs::write(&config, setup)?;
            let output = job.execute(desk);
            let RunUpdate::Finish {
                success: true,
                result,
                ..
            } = job.settle(&paths, &path, output)?
            else {
                anyhow::bail!("expected a successful reply")
            };
            assert!(result.ends_with("explicit-request"));
            assert!(!result.contains("三个具体要点"));
            for marker in [
                "job-title",
                "explicit-request",
                "selected-skill",
                "old-text",
                "fix-this",
            ] {
                assert!(result.contains(marker));
            }
            assert_eq!(state(&path)?, Some(BackgroundState::Finishing));
            assert!(desk.stop_background(item, job.run).is_err());
            // Lose the resident after a complete response. Local settlement
            // must preserve the delivery, publication still needs authority.
            paths.compare_write_state(&phase, Some("finishing"), b"running")?;
            let socket = paths.socket_path();
            let offline = socket.with_extension("offline");
            fs::rename(&socket, &offline)?;
            let body = "汉字\n\"".repeat(1024);
            let update = job.settle(&paths, &path, Ok(body.clone()))?;
            journal::stage(&paths, &path, &update)?;
            let published = desk.publish_background(item, job.run, update.clone(), 5);
            fs::rename(offline, socket)?;
            assert!(published.is_err());
            assert_eq!(journal::load(&paths, &path)?, update);
            assert!(
                matches!(update, RunUpdate::Finish { success: true, result, .. } if result == body)
            );
            // Recreate the opposite order of the same race on this test fixture.
            paths.compare_write_state(&phase, Some("finishing"), b"running")?;
            desk.stop_background(item, job.run)?;
            assert!(matches!(
                job.settle(&paths, &path, Ok(body))?,
                RunUpdate::Stop { .. }
            ));
            Ok(())
        })
    }
}
