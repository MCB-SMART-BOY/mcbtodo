use mcbtodo_ports::workflow::{
    EffectId, EffectIntent, EffectObservation, EffectReceipt, PendingEffect, WorkflowEffectStore,
};
use mcbtodo_workflow::{NodeStatus, Scalar};

use super::*;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS workflow_effect_intents (
        id TEXT PRIMARY KEY NOT NULL,
        run_id TEXT NOT NULL REFERENCES workflow_runs(id),
        node TEXT NOT NULL,
        position INTEGER NOT NULL CHECK (position >= 0),
        payload TEXT NOT NULL,
        phase TEXT NOT NULL CHECK (phase IN ('intent','armed','receipted','uncertain')),
        UNIQUE (run_id,position)
    ) STRICT;
    CREATE UNIQUE INDEX IF NOT EXISTS workflow_one_pending_effect ON workflow_effect_intents(run_id)
        WHERE phase IN ('intent','armed');
    CREATE TABLE IF NOT EXISTS workflow_effect_receipts (
        effect_id TEXT PRIMARY KEY NOT NULL REFERENCES workflow_effect_intents(id),
        attempt_id TEXT NOT NULL UNIQUE REFERENCES workflow_attempts(id),
        payload TEXT NOT NULL
    ) STRICT;";

pub(super) fn recover(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "UPDATE workflow_runs SET state='pending',current_node=NULL,detail=NULL
         WHERE state='running' AND EXISTS (
             SELECT 1 FROM workflow_effect_intents i JOIN workflow_attempts a
                ON a.run_id=i.run_id AND a.node=i.node AND a.expected_steps=i.position+1
             WHERE i.run_id=workflow_runs.id AND i.node=workflow_runs.current_node
               AND a.revision=workflow_runs.revision AND a.state='started'
               AND i.phase IN ('intent','armed')
               AND i.position=(SELECT count(*) FROM workflow_steps WHERE run_id=i.run_id));
         UPDATE workflow_effect_intents SET phase='uncertain'
         WHERE phase IN ('intent','armed') AND EXISTS (
             SELECT 1 FROM workflow_runs r
             WHERE r.id=workflow_effect_intents.run_id AND r.state<>'pending');",
    )?;
    Ok(())
}

impl RunStore {
    pub(super) fn has_pending_effect(&self, run_id: Uuid) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM workflow_effect_intents
             WHERE run_id=?1 AND phase IN ('intent','armed'))",
            [run_id.to_string()],
            |row| row.get(0),
        )?)
    }

    fn effect_attempt(
        &self,
        tx: &Transaction<'_>,
        attempt: &WorkflowAttempt,
        id: EffectId,
    ) -> Result<(RunSummary, PendingEffect)> {
        let run = self.attempt_run(attempt)?;
        let pending = self
            .pending_effect(run.id)?
            .context("Task effect intent is no longer active")?;
        ensure!(
            run.state == RunState::Running
                && pending.intent.id == id
                && pending.intent.node == attempt.node
                && pending.intent.revision == attempt.revision
                && pending.intent.position == run.step_count,
            "Task effect attempt is no longer bound to its intent"
        );
        let current: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM workflow_attempts
             WHERE id=?1 AND run_id=?2 AND revision=?3 AND node=?4 AND epoch=?5
               AND expected_steps=?6 AND state='started')",
            attempt_params(attempt),
            |row| row.get(0),
        )?;
        ensure!(current, "Task effect attempt is stale or fenced");
        Ok((run, pending))
    }
}

impl WorkflowEffectStore for RunStore {
    fn pending_effect(&self, run_id: Uuid) -> Result<Option<PendingEffect>> {
        let row: Option<(String, bool)> = self
            .0
            .query_row(
                "SELECT payload, phase='armed' FROM workflow_effect_intents
             WHERE run_id=?1 AND phase IN ('intent','armed')",
                [run_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(payload, armed)| {
            Ok(PendingEffect {
                intent: serde_json::from_str(&payload)?,
                armed,
            })
        })
        .transpose()
    }

    fn claim_effect(&self, run: &RunSummary, intent: &EffectIntent) -> Result<WorkflowAttempt> {
        let tx = self.write_transaction()?;
        ensure!(
            run.state == RunState::Pending,
            "Task effect run is not pending"
        );
        validate_binding(intent, run.id, &run.revision, &intent.node, run.step_count)?;
        match self.pending_effect(run.id)? {
            Some(pending) => ensure!(pending.intent == *intent, "Task effect intent was changed"),
            None => {
                tx.execute(
                    "INSERT INTO workflow_effect_intents(id,run_id,node,position,payload,phase)
                     VALUES (?1,?2,?3,?4,?5,'intent')",
                    params![
                        intent.id.0.to_string(),
                        run.id.to_string(),
                        intent.node,
                        intent.position,
                        serde_json::to_string(intent)?,
                    ],
                )?;
            }
        }
        let attempt = Self::insert_attempt(
            &tx,
            run.clone(),
            ClaimAttempt {
                run_id: run.id,
                revision: &run.revision,
                node: &intent.node,
                expected_steps: run
                    .step_count
                    .checked_add(1)
                    .context("Task effect position overflow")?,
            },
        )?;
        tx.execute(
            "UPDATE workflow_attempts SET state='started' WHERE id=?1",
            [attempt.id.to_string()],
        )?;
        tx.commit()?;
        Ok(attempt)
    }

    fn arm_effect(&self, attempt: &WorkflowAttempt, pending: &PendingEffect) -> Result<()> {
        let tx = self.write_transaction()?;
        let (_, current) = self.effect_attempt(&tx, attempt, pending.intent.id)?;
        ensure!(
            current.intent == pending.intent && current.armed == pending.armed,
            "Task effect fence changed"
        );
        tx.execute(
            "UPDATE workflow_effect_intents SET phase='armed' WHERE id=?1",
            [pending.intent.id.0.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn commit_effect(
        &self,
        attempt: &WorkflowAttempt,
        id: EffectId,
        observation: EffectObservation,
        trace: &str,
    ) -> Result<()> {
        let tx = self.write_transaction()?;
        let (run, pending) = self.effect_attempt(&tx, attempt, id)?;
        ensure!(pending.armed, "Task effect publication was not armed");
        validate_trace(&pending.intent, trace)?;
        let receipt = EffectReceipt {
            effect_id: id,
            task_id: id.0,
            project_id: pending.intent.project_id,
            document_sha256: pending.intent.document_sha256,
            attempt_id: attempt.id,
            observation,
            recorded_at: Utc::now(),
        };
        let json = serde_json::to_string(&receipt)?;
        let artifact = WorkflowArtifact {
            media_type: "application/json",
            bytes: json.as_bytes().to_vec(),
        };
        append_step(&tx, &run, trace, Some(&artifact))?;
        tx.execute(
            "INSERT INTO workflow_effect_receipts(effect_id,attempt_id,payload) VALUES(?1,?2,?3)",
            params![id.0.to_string(), attempt.id.to_string(), json],
        )?;
        tx.execute(
            "UPDATE workflow_effect_intents SET phase='receipted' WHERE id=?1",
            [id.0.to_string()],
        )?;
        tx.execute(
            "UPDATE workflow_attempts SET state='committed' WHERE id=?1",
            [attempt.id.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn mark_effect_unknown(
        &self,
        attempt: &WorkflowAttempt,
        id: EffectId,
        reason: &str,
    ) -> Result<()> {
        let tx = self.write_transaction()?;
        let (run, _) = self.effect_attempt(&tx, attempt, id)?;
        let detail = format!(
            "Task effect {}: {}",
            id.0,
            reason.chars().take(512).collect::<String>()
        );
        update_state(
            &tx,
            &run,
            RunState::OutcomeUnknown,
            Some(&attempt.node),
            Some(&detail),
        )?;
        tx.execute(
            "UPDATE workflow_effect_intents SET phase='uncertain' WHERE id=?1",
            [id.0.to_string()],
        )?;
        tx.execute(
            "UPDATE workflow_attempts SET state='invalidated' WHERE id=?1",
            [attempt.id.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }
}

pub(super) fn cancel(tx: Transaction<'_>, run: &RunSummary) -> Result<()> {
    let (id, node): (String,String) = tx.query_row(
        "SELECT id,node FROM workflow_effect_intents WHERE run_id=?1 AND phase IN ('intent','armed')",
        [run.id.to_string()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let detail = format!("Task effect {id}: cancelled with an unreconciled intent");
    update_state(
        &tx,
        run,
        RunState::OutcomeUnknown,
        Some(&node),
        Some(&detail),
    )?;
    tx.execute(
        "UPDATE workflow_effect_intents SET phase='uncertain' WHERE id=?1",
        [id],
    )?;
    tx.commit()?;
    Ok(())
}

fn validate_binding(
    intent: &EffectIntent,
    run_id: Uuid,
    revision: &str,
    node: &str,
    position: u32,
) -> Result<()> {
    ensure!(
        intent.run_id == run_id
            && intent.revision == revision
            && intent.node == node
            && intent.position == position
            && intent.id == EffectId::task_create(run_id, node, position),
        "invalid Task effect identity or run binding"
    );
    let components = intent.project_path.split('/').collect::<Vec<_>>();
    ensure!(
        matches!(components.as_slice(), ["projects", slug, "project.md"] if !matches!(*slug, "" | "." | ".."))
            && intent.title.len() <= 64 * 1024
            && !intent.title.trim().is_empty()
            && !intent.title.chars().any(char::is_control)
            && [&intent.project_sha256, &intent.document_sha256]
                .into_iter()
                .all(|hash| hash.len() == 64
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))),
        "invalid Task effect input or document binding"
    );
    Ok(())
}

fn validate_trace(intent: &EffectIntent, trace: &str) -> Result<()> {
    let step = decode_trace(trace, intent.run_id, intent.position as usize)?;
    let project_id = match step.inputs.get("project_id") {
        Some(Scalar::String(id)) => Uuid::parse_str(id).ok(),
        _ => None,
    };
    ensure!(
        step.status == NodeStatus::Succeeded
            && step.node == intent.node
            && project_id == Some(intent.project_id)
            && step.inputs.get("title") == Some(&Scalar::String(intent.title.clone())),
        "Task effect receipt does not match the successful trace"
    );
    Ok(())
}

pub(crate) fn validate_effects(db: &Connection) -> Result<()> {
    let mut query = db.prepare(
        "SELECT i.id,i.run_id,i.node,i.position,i.payload,i.phase,r.revision,
                r.state,r.current_node,
                (SELECT count(*) FROM workflow_steps WHERE run_id=i.run_id),
                receipt.attempt_id, receipt.payload, s.trace, s.artifact_type, data.data,
                a.run_id, a.node, a.expected_steps, a.revision, a.state, data.sha256
         FROM workflow_effect_intents i JOIN workflow_runs r ON r.id=i.run_id
         LEFT JOIN workflow_effect_receipts receipt ON receipt.effect_id=i.id
         LEFT JOIN workflow_attempts a ON a.id=receipt.attempt_id
         LEFT JOIN workflow_steps s ON s.run_id=i.run_id AND s.position=i.position
         LEFT JOIN workflow_artifacts data ON data.sha256=s.artifact_hash",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let id = row.get_ref(0)?.as_str()?;
        let run = row.get_ref(1)?.as_str()?;
        let node = row.get_ref(2)?.as_str()?;
        let position: u32 = row.get(3)?;
        let intent: EffectIntent = serde_json::from_str(row.get_ref(4)?.as_str()?)?;
        let phase = row.get_ref(5)?.as_str()?;
        let revision = row.get_ref(6)?.as_str()?;
        let state = row.get_ref(7)?.as_str()?;
        let current_node: Option<String> = row.get(8)?;
        let steps: u32 = row.get(9)?;
        validate_binding(&intent, run.parse()?, revision, node, position)?;
        ensure!(
            intent.id.0.to_string() == id,
            "invalid Task effect row identity"
        );
        if phase == "receipted" {
            let receipt_json = row.get_ref(11)?.as_str()?;
            let receipt: EffectReceipt = serde_json::from_str(receipt_json)?;
            ensure!(
                receipt.effect_id == intent.id
                    && receipt.task_id == intent.id.0
                    && receipt.project_id == intent.project_id
                    && receipt.document_sha256 == intent.document_sha256
                    && receipt.attempt_id.to_string() == row.get_ref(10)?.as_str()?
                    && steps > position
                    && row.get_ref(13)?.as_str()? == "application/json"
                    && row.get_ref(14)?.as_blob()? == receipt_json.as_bytes()
                    && row.get_ref(15)?.as_str()? == run
                    && row.get_ref(16)?.as_str()? == node
                    && position.checked_add(1) == Some(row.get(17)?)
                    && row.get_ref(18)?.as_str()? == revision
                    && row.get_ref(19)?.as_str()? == "committed"
                    && row.get_ref(20)?.as_str()?
                        == hex::encode(Sha256::digest(receipt_json.as_bytes())),
                "invalid Task effect receipt binding"
            );
            validate_trace(&intent, row.get_ref(12)?.as_str()?)?;
        } else {
            ensure!(
                position == steps
                    && row.get_ref(10)? == rusqlite::types::ValueRef::Null
                    && match phase {
                        "intent" | "armed" =>
                            state == "pending"
                                || (state == "running" && current_node.as_deref() == Some(node)),
                        "uncertain" =>
                            state == "outcome_unknown" && current_node.as_deref() == Some(node),
                        _ => false,
                    },
                "invalid Task effect state"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: Uuid = Uuid::from_u128(20);
    const RUN: Uuid = Uuid::from_u128(50);
    const REVISION: &str = "published-revision";

    fn intent(run: &RunSummary) -> EffectIntent {
        EffectIntent {
            id: EffectId::task_create(run.id, "create", run.step_count),
            run_id: run.id,
            revision: run.revision.clone(),
            node: "create".into(),
            position: run.step_count,
            project_id: PROJECT,
            title: "Task".into(),
            project_path: "projects/project/project.md".into(),
            project_sha256: "a".repeat(64),
            document_sha256: "b".repeat(64),
        }
    }

    fn trace() -> String {
        serde_json::json!({
            "node": "create", "status": "succeeded", "outcome": "success",
            "inputs": {"title": "Task", "project_id": PROJECT}, "outputs": {}, "reason": "",
        })
        .to_string()
    }

    #[test]
    fn restart_fences_stale_attempt_and_receipt_commit_is_atomic() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workflow.sqlite3");
        let (original, old_attempt) = {
            let store = RunStore::open(&path)?;
            let run = store.enqueue_if_absent(RUN, REVISION, None)?;
            let original = intent(&run);
            let attempt = store.claim_effect(&run, &original)?;
            assert!(store.claim_effect(&run, &original).is_err());
            store.arm_effect(&attempt, &store.pending_effect(RUN)?.unwrap())?;
            validate_effects(&store.0)?;
            (original, attempt)
        };

        let store = RunStore::open(&path)?;
        let run = store.get(RUN)?.unwrap();
        assert_eq!(run.state, RunState::Pending);
        let mut changed = original.clone();
        changed.title = "Another task".into();
        assert!(store.claim_effect(&run, &changed).is_err());
        let attempt = store.claim_effect(&run, &original)?;
        assert!(attempt.epoch > old_attempt.epoch);
        let active = store.pending_effect(RUN)?.unwrap();
        assert!(active.armed);
        assert!(store.arm_effect(&old_attempt, &active).is_err());
        assert!(
            store
                .mark_effect_unknown(&old_attempt, original.id, "stale error")
                .is_err()
        );
        let trace = trace();
        let submit = |attempt| {
            store.commit_effect(attempt, original.id, EffectObservation::Reconciled, &trace)
        };
        assert!(submit(&old_attempt).is_err());
        assert!(
            store
                .commit_result(AttemptResult {
                    attempt: &attempt,
                    trace: &trace,
                    artifact: None,
                    agent_unused: Default::default(),
                })
                .is_err()
        );
        store.0.execute_batch(
            "CREATE TEMP TRIGGER interrupt_receipt BEFORE INSERT ON workflow_effect_receipts
             BEGIN SELECT RAISE(ABORT, 'injected receipt transaction failure'); END;",
        )?;
        assert!(submit(&attempt).is_err());
        assert_eq!(store.get(RUN)?.unwrap().state, RunState::Running);
        assert!(store.history(RUN)?.is_empty());
        validate_effects(&store.0)?;
        store.0.execute_batch("DROP TRIGGER interrupt_receipt;")?;
        submit(&attempt)?;
        assert!(submit(&attempt).is_err());
        assert_eq!(store.history(RUN)?.len(), 1);
        validate_effects(&store.0)?;
        store
            .0
            .execute("UPDATE workflow_effect_receipts SET payload='{}'", [])?;
        assert!(validate_effects(&store.0).is_err());
        Ok(())
    }

    #[test]
    fn cancelling_pending_recovery_keeps_intent_and_does_not_requeue() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workflow.sqlite3");
        {
            let store = RunStore::open(&path)?;
            let run = store.enqueue_if_absent(RUN, REVISION, None)?;
            store.claim_effect(&run, &intent(&run))?;
        }
        {
            let store = RunStore::open(&path)?;
            let run = store.get(RUN)?.unwrap();
            store.transition(&run, RunState::Cancelled, None, None)?;
            validate_effects(&store.0)?;
        }
        let store = RunStore::open(&path)?;
        let run = store.get(RUN)?.unwrap();
        assert_eq!(run.state, RunState::OutcomeUnknown);
        assert!(
            run.detail
                .unwrap()
                .contains("cancelled with an unreconciled intent")
        );
        assert!(store.pending_effect(RUN)?.is_none());
        assert!(store.history(RUN)?.is_empty());
        Ok(())
    }
}
