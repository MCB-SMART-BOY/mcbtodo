//! Workflow plan evaluation and durable execution decisions.

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use chrono_tz::Tz;
use mcbtodo_domain::Task;
use mcbtodo_ports::workflow::{
    AgentAttemptClaim, AgentBudgetDenied, AttemptResult, ClaimAttempt,
    WorkflowArtifact as Artifact, WorkflowAttempt, WorkflowHistoryStore, WorkflowRepository,
};
use mcbtodo_vault::WriteError;
use mcbtodo_workflow::{
    JobKind, NodeJob, NodeOutcome, NodeStatus, Progress, RevisionStore, Scalar, ScriptRunner,
    SimulationTrace, StepTrace, WorkflowRevision, WorkflowStatus, advance,
    run::{RunState, RunSummary},
};
use serde_json::json;
use uuid::Uuid;

use crate::{VaultCommands, VaultQueries, workflow_runtime::encode_trace};

pub struct PreparedRun {
    run: RunSummary,
    progress: PreparedProgress,
}

enum PreparedProgress {
    Fail(String),
    Complete(SimulationTrace),
    Next {
        job: NodeJob,
        steps: Vec<StepTrace>,
        revision: Box<WorkflowRevision>,
        has_prior_agent_step: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DispatchClass {
    Host,
    Script,
    Agent,
}

impl PreparedRun {
    pub fn id(&self) -> Uuid {
        self.run.id
    }

    pub fn dispatch_class(&self) -> Option<DispatchClass> {
        match &self.progress {
            PreparedProgress::Fail(_) => None,
            PreparedProgress::Complete(_) => Some(DispatchClass::Host),
            PreparedProgress::Next { job, .. } => Some(match job.kind {
                JobKind::Action { .. } | JobKind::Approval { .. } => DispatchClass::Host,
                JobKind::Script { .. } => DispatchClass::Script,
                JobKind::Agent { .. } => DispatchClass::Agent,
            }),
        }
    }

    pub fn read(
        run: RunSummary,
        store: &dyn WorkflowHistoryStore,
        revisions: &RevisionStore,
    ) -> Self {
        Self {
            progress: Self::evaluate(&run, store, revisions).unwrap_or_else(PreparedProgress::Fail),
            run,
        }
    }

    fn evaluate(
        run: &RunSummary,
        store: &dyn WorkflowHistoryStore,
        revisions: &RevisionStore,
    ) -> Result<PreparedProgress, String> {
        let revision = revisions
            .load(&run.revision)
            .map_err(|error| format!("Could not load published revision: {error}"))?;
        let evaluation_error =
            |error: &dyn std::fmt::Display| format!("Could not evaluate workflow: {error}");
        let history = store
            .history(run.id)
            .map_err(|error| evaluation_error(&error))?;
        match advance(revision.plan(), &history).map_err(|error| evaluation_error(&error))? {
            Progress::Complete(trace) => Ok(PreparedProgress::Complete(trace)),
            Progress::Next { job, steps } => {
                let has_prior_agent_step = matches!(job.kind, JobKind::Agent { .. })
                    && history.iter().any(|step| {
                        step.status != NodeStatus::Skipped && revision.plan().is_agent(&step.node)
                    });
                Ok(PreparedProgress::Next {
                    job,
                    steps,
                    revision: Box::new(revision),
                    has_prior_agent_step,
                })
            }
        }
    }
}

pub enum IsolatedScriptRunner {
    Bash,
    Nushell,
}

pub enum WorkerDispatch {
    Agent {
        run: RunSummary,
        job: NodeJob,
        capability: String,
        has_prior_agent_step: bool,
    },
    Script {
        run: RunSummary,
        job: NodeJob,
        source: Vec<u8>,
        runner: IsolatedScriptRunner,
        timeout_seconds: u32,
        executable: Option<Vec<u8>>,
    },
}

pub enum WorkerResult {
    Finished(JobResult),
    AgentOutcomeUnknown { provider_id: String },
}

pub struct JobResult {
    pub outcome: NodeOutcome,
    pub artifact: Option<Artifact>,
}

#[derive(Debug, thiserror::Error)]
#[error("Vault write was published before durability could be confirmed: {0}")]
struct UncertainWrite(#[source] WriteError);

pub struct WorkflowExecution<'a> {
    pub store: &'a dyn WorkflowRepository,
}

impl WorkflowExecution<'_> {
    fn run(&self, id: Uuid) -> Result<RunSummary> {
        self.store
            .get(id)?
            .context("Known workflow run missing from database")
    }

    pub fn advance_run(
        &self,
        prepared: PreparedRun,
        vault: impl FnOnce() -> Result<(PathBuf, Tz)>,
    ) -> Result<Option<WorkerDispatch>> {
        let PreparedRun { mut run, progress } = prepared;
        let (steps, next, revision, has_prior_agent_step) = match progress {
            PreparedProgress::Complete(trace) => {
                let state = match trace.status {
                    WorkflowStatus::Succeeded => RunState::Succeeded,
                    WorkflowStatus::Failed => RunState::Failed,
                };
                let remaining = &trace.steps[run.step_count as usize..];
                self.record_automatic(&mut run, remaining)?;
                if run.state == RunState::Failed {
                    return Ok(None);
                }
                self.store.transition(&run, state, None, None)?;
                return Ok(None);
            }
            PreparedProgress::Next {
                job,
                steps,
                revision,
                has_prior_agent_step,
            } => (steps, job, revision, has_prior_agent_step),
            PreparedProgress::Fail(detail) => {
                self.fail(&run, &detail)?;
                return Ok(None);
            }
        };
        self.record_automatic(&mut run, &steps)?;
        if run.state == RunState::Failed {
            return Ok(None);
        }
        match &next.kind {
            JobKind::Approval { prompt } => {
                self.store
                    .transition(&run, RunState::Waiting, Some(&next.node), Some(prompt))
            }
            JobKind::Action {
                action: "report.create",
            } => {
                let content = &next.inputs["summary"];
                let Scalar::String(summary) = content else {
                    self.fail(&run, "Invalid report summary")?;
                    return Ok(None);
                };
                self.finish_job(
                    &run,
                    &next,
                    JobResult {
                        outcome: NodeOutcome::Succeeded {
                            outputs: Default::default(),
                        },
                        artifact: Some(Artifact {
                            media_type: "text/markdown",
                            bytes: summary.as_bytes().to_vec(),
                        }),
                    },
                )
            }
            JobKind::Action {
                action: "task.create",
            } => self.run_task_create(&run, next, vault),
            JobKind::Action { action } => self.fail(
                &run,
                &format!("Action `{action}` is unavailable for this run"),
            ),
            JobKind::Agent { capability } => {
                let capability = capability.clone();
                return Ok(Some(WorkerDispatch::Agent {
                    run,
                    job: next,
                    capability,
                    has_prior_agent_step,
                }));
            }
            JobKind::Script { .. } => return self.prepare_script(run, next, &revision),
        }?;
        Ok(None)
    }

    fn record_automatic<'a>(
        &self,
        run: &mut RunSummary,
        steps: impl IntoIterator<Item = &'a StepTrace>,
    ) -> Result<()> {
        for step in steps {
            if !self.finish_step(run, step, None)? {
                run.state = RunState::Failed;
                break;
            }
            run.step_count += 1;
        }
        Ok(())
    }

    fn run_task_create(
        &self,
        run: &RunSummary,
        job: NodeJob,
        vault: impl FnOnce() -> Result<(PathBuf, Tz)>,
    ) -> Result<()> {
        self.store
            .transition(run, RunState::Running, Some(&job.node), None)?;
        let result = execute_task_create(vault, &job);
        let active = self.run(run.id)?;
        match result {
            Ok(result) => self.finish_job(&active, &job, result),
            Err(error) if error.is::<UncertainWrite>() => self.store.transition(
                &active,
                RunState::OutcomeUnknown,
                active.current_node.as_deref(),
                Some("Vault publication may have completed but durability is uncertain"),
            ),
            Err(error) => self.fail(&active, &format!("Action `{}` failed: {error}", job.node)),
        }
    }

    fn prepare_script(
        &self,
        run: RunSummary,
        job: NodeJob,
        revision: &WorkflowRevision,
    ) -> Result<Option<WorkerDispatch>> {
        if !self.store.authorized(&run.revision, &job.node)? {
            self.fail(
                &run,
                &format!(
                    "Script `{}` requires authorization for revision {}",
                    job.node, run.revision
                ),
            )?;
            return Ok(None);
        }
        let JobKind::Script {
            source,
            runner,
            timeout_seconds,
            capabilities,
        } = &job.kind
        else {
            unreachable!()
        };
        let executable = match capabilities.as_slice() {
            [] => None,
            [capability] if capability.kind == "process.exec" => {
                let Some(executable) = revision.script_sources().get(&capability.scope) else {
                    self.fail(&run, "Published executable bytes are missing")?;
                    return Ok(None);
                };
                Some(executable.clone())
            }
            _ => {
                self.fail(&run, "Sandbox cannot enforce the requested capabilities")?;
                return Ok(None);
            }
        };
        let Some(bytes) = revision.script_sources().get(source).cloned() else {
            self.fail(&run, "Published script bytes are missing")?;
            return Ok(None);
        };
        let runner = match runner {
            ScriptRunner::Bash => IsolatedScriptRunner::Bash,
            ScriptRunner::Nushell => IsolatedScriptRunner::Nushell,
            ScriptRunner::Python => {
                self.fail(
                    &run,
                    "Python runner is not available in the isolation profile",
                )?;
                return Ok(None);
            }
        };
        let timeout_seconds = *timeout_seconds;
        Ok(Some(WorkerDispatch::Script {
            run,
            job,
            source: bytes,
            runner,
            timeout_seconds,
            executable,
        }))
    }

    pub fn claim_agent(
        &self,
        run: &RunSummary,
        node: &str,
        has_prior_agent_step: bool,
    ) -> Result<Option<AgentAttemptClaim>> {
        match self
            .store
            .claim_agent(worker_claim(run, node)?, has_prior_agent_step)
        {
            Ok(reservation) => Ok(Some(reservation)),
            Err(error) if error.is::<AgentBudgetDenied>() => {
                self.fail(run, &format!("Agent node `{node}` denied: {error}"))?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    pub fn claim_script(&self, run: &RunSummary, node: &str) -> Result<WorkflowAttempt> {
        self.store.claim_attempt(worker_claim(run, node)?)
    }

    /// The supervisor supplies a validated result and information from its monotonic clock.
    pub fn finish_worker(
        &self,
        attempt: &WorkflowAttempt,
        job: &NodeJob,
        result: Result<WorkerResult>,
        elapsed_reason: Option<&str>,
        agent_unused: Duration,
    ) -> Result<Option<String>> {
        let run = self.run(attempt.run_id)?;
        if run.state == RunState::Cancelling {
            self.store.mark_unknown(
                attempt,
                "Cancellation raced with active work; side effects may have occurred",
            )?;
        } else if let Some(reason) = elapsed_reason {
            self.store.mark_unknown(attempt, reason)?;
        } else {
            match result {
                Ok(WorkerResult::Finished(result)) => {
                    self.finish_worker_job(attempt, job, result, agent_unused)?;
                }
                Ok(WorkerResult::AgentOutcomeUnknown { provider_id }) => {
                    if !matches!(job.kind, JobKind::Agent { .. }) {
                        self.store.mark_unknown(
                            attempt,
                            "Worker reported an Agent outcome for a non-Agent job",
                        )?;
                    } else {
                        self.store.mark_unknown(
                            attempt,
                            &format!(
                                "Agent provider {provider_id} did not yield a trustworthy result"
                            ),
                        )?;
                        return Ok(Some(provider_id));
                    }
                }
                Err(error) => self.store.mark_unknown(
                    attempt,
                    &format!("Worker result failed validation: {error}"),
                )?,
            }
        }
        Ok(None)
    }

    fn finish_worker_job(
        &self,
        attempt: &WorkflowAttempt,
        job: &NodeJob,
        result: JobResult,
        agent_unused: Duration,
    ) -> Result<()> {
        let step = match job.complete(result.outcome) {
            Ok(step) => step,
            Err(error) if matches!(job.kind, JobKind::Agent { .. }) => {
                return self
                    .store
                    .mark_unknown(attempt, &format!("Agent output failed validation: {error}"));
            }
            Err(error) => job.complete(NodeOutcome::Failed {
                message: error.to_string(),
            })?,
        };
        let trace = match encode_trace(&step) {
            Ok(trace) => trace,
            Err(_) => {
                let detail = format!("Node `{}` exceeded the trace size limit", step.node);
                self.store.fail_attempt(attempt, &detail)?;
                return Ok(());
            }
        };
        match self.store.commit_result(AttemptResult {
            attempt,
            trace: &trace,
            artifact: result.artifact.as_ref(),
            agent_unused,
        }) {
            Ok(()) => Ok(()),
            Err(error) => {
                let current = self.run(attempt.run_id)?;
                if current.state == RunState::Running {
                    self.store.mark_unknown(
                        attempt,
                        "Worker result could not be durably committed; the external outcome is uncertain.",
                    )?;
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }

    fn finish_job(&self, run: &RunSummary, job: &NodeJob, result: JobResult) -> Result<()> {
        let step = match job.complete(result.outcome) {
            Ok(step) => step,
            Err(error) => job.complete(NodeOutcome::Failed {
                message: error.to_string(),
            })?,
        };
        self.finish_step(run, &step, result.artifact.as_ref())?;
        Ok(())
    }

    fn finish_step(
        &self,
        run: &RunSummary,
        trace: &StepTrace,
        artifact: Option<&Artifact>,
    ) -> Result<bool> {
        // Leave room in the frame for the trace envelope and artifact metadata.
        let encoded = match encode_trace(trace) {
            Ok(encoded) => encoded,
            Err(_) => {
                self.fail(
                    run,
                    &format!("Node `{}` exceeded the trace size limit", trace.node),
                )?;
                return Ok(false);
            }
        };
        self.store.append_host_step(run, &encoded, artifact)?;
        Ok(true)
    }

    pub fn fail(&self, run: &RunSummary, message: &str) -> Result<()> {
        // Bound the inspect frame even when an invalid definition has a very long diagnostic.
        let detail: String = message.chars().take(512).collect();
        self.store
            .transition(run, RunState::Failed, None, Some(&detail))
    }
}

fn execute_task_create(
    vault: impl FnOnce() -> Result<(PathBuf, Tz)>,
    job: &NodeJob,
) -> Result<JobResult> {
    let (Some(Scalar::String(project_id)), Some(Scalar::String(title))) =
        (job.inputs.get("project_id"), job.inputs.get("title"))
    else {
        anyhow::bail!("Task action requires a project UUID and a title");
    };
    let project_id = project_id.parse().context("Invalid project UUID")?;
    let (root, timezone) = vault()?;
    let expected_revision = VaultQueries::new(&root, timezone)
        .project_revision(project_id)?
        .context("Task action project is missing")?;
    let id = Uuid::new_v4();
    let result = VaultCommands::new(&root, timezone).capture_task(
        Task::new(id, project_id),
        title.clone(),
        String::new(),
        expected_revision,
    );
    match result {
        Ok(_) => Ok(JobResult {
            outcome: NodeOutcome::Succeeded {
                outputs: Default::default(),
            },
            artifact: Some(Artifact {
                media_type: "application/json",
                bytes: serde_json::to_vec(&json!({"task_id": id, "project_id": project_id}))?,
            }),
        }),
        Err(error @ WriteError::PublishedButNotSynced { .. }) => Err(UncertainWrite(error).into()),
        Err(error) => Ok(JobResult {
            outcome: NodeOutcome::Failed {
                message: error.to_string().chars().take(1024).collect(),
            },
            artifact: None,
        }),
    }
}

pub fn worker_claim<'a>(run: &'a RunSummary, node: &'a str) -> Result<ClaimAttempt<'a>> {
    Ok(ClaimAttempt {
        run_id: run.id,
        revision: &run.revision,
        node,
        expected_steps: run
            .step_count
            .checked_add(1)
            .context("workflow step count overflow")?,
    })
}
