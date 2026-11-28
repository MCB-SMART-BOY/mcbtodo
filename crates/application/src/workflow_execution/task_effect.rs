use mcbtodo_domain::Task;
use mcbtodo_ports::workflow::{
    EffectId, EffectIntent, EffectObservation, PendingEffect, WorkflowAttempt,
};
use mcbtodo_vault::{TaskEffectEvent, TaskEffectObservation, TaskEffectTarget, VaultStore};
use mcbtodo_workflow::{Scalar, action::TASK_CREATE_V2};

use super::*;

impl WorkflowExecution<'_> {
    pub(super) fn start_task_effect(
        &self,
        run: &RunSummary,
        job: &NodeJob,
        vault: &ResolveVault<'_>,
    ) -> Result<()> {
        let planned = (|| -> Result<_> {
            let trace = success_trace(job)?;
            let (project_id, title) = task_inputs(job)?;
            let id = EffectId::task_create(run.id, &job.node, run.step_count);
            let (root, timezone) = vault()?;
            let vault = VaultStore::new(root, timezone);
            let task = Task::new(id.0, project_id);
            let target = vault.plan_task_effect(&task, title)?;
            Ok((
                trace,
                vault,
                EffectIntent {
                    id,
                    run_id: run.id,
                    revision: run.revision.clone(),
                    node: job.node.clone(),
                    position: run.step_count,
                    project_id,
                    title: title.to_owned(),
                    project_path: target.project_path,
                    project_sha256: target.project_sha256,
                    document_sha256: target.document_sha256,
                },
            ))
        })();
        let (trace, vault, intent) = match planned {
            Ok(planned) => planned,
            Err(error) => {
                return self.fail(run, &format!("Could not prepare Task effect: {error}"));
            }
        };
        crash_checkpoint("before-intent");
        let attempt = self.store.claim_effect(run, &intent)?;
        crash_checkpoint("after-intent");
        self.apply_task_effect(
            &attempt,
            &PendingEffect {
                intent,
                armed: false,
            },
            &trace,
            &vault,
        )
    }

    pub(super) fn recover_task_effect(
        &self,
        run: &RunSummary,
        job: Option<&NodeJob>,
        pending: PendingEffect,
        resolve_vault: &ResolveVault<'_>,
    ) -> Result<()> {
        let intent = &pending.intent;
        let attempt = self.store.claim_effect(run, intent)?;
        let validated = (|| -> Result<_> {
            let job = job.context("published workflow does not resume at the Task effect")?;
            anyhow::ensure!(
                matches!(job.kind, JobKind::Action { descriptor } if *descriptor == TASK_CREATE_V2)
                    && job.node == intent.node
                    && task_inputs(job)? == (intent.project_id, intent.title.as_str()),
                "published Action inputs differ from the original intent"
            );
            let trace = success_trace(job)?;
            let (root, timezone) = resolve_vault()?;
            Ok((VaultStore::new(root, timezone), trace))
        })();
        match validated {
            Ok((vault, trace)) => self.apply_task_effect(&attempt, &pending, &trace, &vault),
            Err(error) => self
                .store
                .mark_effect_unknown(&attempt, intent.id, &error.to_string()),
        }
    }

    fn apply_task_effect(
        &self,
        attempt: &WorkflowAttempt,
        pending: &PendingEffect,
        trace: &str,
        vault: &VaultStore,
    ) -> Result<()> {
        let intent = &pending.intent;
        let observation = vault.apply_task_effect(
            &Task::new(intent.id.0, intent.project_id),
            &intent.title,
            &TaskEffectTarget {
                project_path: intent.project_path.clone(),
                project_sha256: intent.project_sha256.clone(),
                document_sha256: intent.document_sha256.clone(),
            },
            pending.armed,
            |checkpoint| match checkpoint {
                TaskEffectEvent::Fence => self.store.arm_effect(attempt, pending),
                TaskEffectEvent::BeforeVisible => {
                    crash_checkpoint("before-vault-visible");
                    Ok(())
                }
                TaskEffectEvent::AfterVisible => {
                    crash_checkpoint("after-vault-visible");
                    Ok(())
                }
            },
        );
        let observation = match observation {
            Ok(TaskEffectObservation::Published) => EffectObservation::Published,
            Ok(TaskEffectObservation::Reconciled) => EffectObservation::Reconciled,
            Err(error) => {
                return self
                    .store
                    .mark_effect_unknown(attempt, intent.id, &error.to_string());
            }
        };
        crash_checkpoint("before-receipt");
        if let Err(error) = self
            .store
            .commit_effect(attempt, intent.id, observation, trace)
        {
            // This CAS cannot replace a committed receipt even if the commit outcome was ambiguous.
            return self.store.mark_effect_unknown(
                attempt,
                intent.id,
                &format!("receipt could not be committed: {error}"),
            );
        }
        crash_checkpoint("after-receipt");
        Ok(())
    }
}

fn task_inputs(job: &NodeJob) -> Result<(Uuid, &str)> {
    let (Some(Scalar::String(project_id)), Some(Scalar::String(title))) =
        (job.inputs.get("project_id"), job.inputs.get("title"))
    else {
        anyhow::bail!("Task action requires a project UUID and a title");
    };
    Ok((project_id.parse().context("Invalid project UUID")?, title))
}

fn success_trace(job: &NodeJob) -> Result<String> {
    encode_trace(&job.complete(NodeOutcome::Succeeded {
        outputs: Default::default(),
    })?)
}

fn crash_checkpoint(_phase: &str) {
    #[cfg(all(debug_assertions, feature = "effect-crash-test"))]
    if std::env::var("MCBTODO_TEST_EFFECT_CRASH").as_deref() == Ok(_phase) {
        std::process::abort();
    }
}
