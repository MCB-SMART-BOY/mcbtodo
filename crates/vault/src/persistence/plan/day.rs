//! Reviewed plans change existing work. The persisted row order is for
//! presentation. Every selected edit refers to one locked source observation.
use super::*;
use crate::{VaultObservation, VaultSession, projection::ProjectionError};
use mcbtodo_domain::{Edit, planning::*, time::DateTimeSpan};
mod catalogue;
mod prepare;
use catalogue::Catalogue;
pub(super) use catalogue::Commit;
use prepare::Preview;
type Observation = Result<VaultObservation, ProjectionError>;

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    timezone: Tz,
    nonce: Id,
    plan: DayPlan,
    originals: BTreeMap<Id, Original>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Original {
    source: String,
    after: String,
}

fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}
impl Record {
    fn preview(&mut self, vault: &Vault) -> Result<Preview> {
        self.plan.issues.clear();
        self.plan.conflicts.clear();
        self.plan.proof.clear();
        let preview = Preview::make(self, vault)?;
        self.plan.proof = hash(&serde_json::to_string(&(
            self.nonce,
            vault.timezone(),
            &self.plan,
            &preview.signature,
        ))?);
        Ok(preview)
    }
}

type Select = fn(&Vault, &str) -> Result<Id>;
type Validate = fn(&str) -> Result<()>;

impl VaultSession {
    pub fn day_plans(&self, root: &Path) -> Result<Vec<PlanSummary>, WriteError> {
        let list = || {
            let root = root.canonicalize()?;
            require_settled(&root)?;
            Catalogue::open(self, &root)?.list()
        };
        list().map_err(WriteError::Storage)
    }

    pub fn day_plan(
        &self,
        root: &Path,
        timezone: Tz,
        action: PlanRequest,
        select: Select,
        validate: Validate,
    ) -> Result<(DayPlan, Observation), WriteError> {
        let store = VaultStore::new(root, timezone).with_session(self.clone());
        let start = Instant::now();
        let (lock, vault) = store.locked_snapshot_with(try_lock)?;
        let mut stats = PlanTimings {
            preflight_ns: ns(start),
            ..Default::default()
        };
        let t = Instant::now();
        let catalogue = Catalogue::open(self, &lock.root).map_err(WriteError::Storage)?;
        let (mut record, proof, save) = match &action {
            PlanRequest::Draft { source, edits } => {
                if !matches!(source.as_str(), "MCP" | "CLI" | "TUI" | "GUI") {
                    return Err(WriteError::InvalidDocument(anyhow!("Unknown plan source")));
                }
                let rows = edits
                    .iter()
                    .map(|edit| PlanChoice {
                        selected: true,
                        edit: edit.clone(),
                    })
                    .collect();
                let plan = DayPlan {
                    id: Id::new_v4(),
                    source: source.clone(),
                    status: PlanStatus::Draft,
                    proof: String::new(),
                    rows: prepare::canonical(&vault, rows, &[], select, validate)
                        .map_err(WriteError::InvalidDocument)?,
                    issues: vec![],
                    conflicts: vec![],
                };
                (
                    Record {
                        timezone,
                        nonce: Id::new_v4(),
                        plan,
                        originals: BTreeMap::new(),
                    },
                    None,
                    true,
                )
            }
            PlanRequest::Show { id } => (
                catalogue.load(*id).map_err(WriteError::InvalidDocument)?,
                None,
                false,
            ),
            PlanRequest::Apply { id, proof }
            | PlanRequest::Undo { id, proof }
            | PlanRequest::Revise { id, proof, .. } => (
                catalogue.load(*id).map_err(WriteError::InvalidDocument)?,
                Some(proof),
                false,
            ),
            _ => {
                return Err(WriteError::InvalidDocument(anyhow!(
                    "Expected a plan request"
                )));
            }
        };
        let mut preview = record
            .preview(&vault)
            .map_err(WriteError::InvalidDocument)?;
        let mut publish = false;
        if let Some(expected) = proof {
            if &record.plan.proof != expected {
                return Err(WriteError::StaleRevision { id: record.plan.id });
            }
            match action {
                PlanRequest::Revise { rows, .. } if record.plan.status == PlanStatus::Draft => {
                    record.plan.rows =
                        prepare::canonical(&vault, rows, &record.plan.rows, select, validate)
                            .map_err(WriteError::InvalidDocument)?;
                    record.nonce = Id::new_v4();
                    preview = record
                        .preview(&vault)
                        .map_err(WriteError::InvalidDocument)?;
                    catalogue.save(&record).map_err(WriteError::Storage)?;
                }
                PlanRequest::Apply { .. } if record.plan.status == PlanStatus::Draft => {
                    publish = true
                }
                PlanRequest::Undo { .. } if record.plan.status == PlanStatus::Applied => {
                    publish = true
                }
                _ => {
                    return Err(WriteError::InvalidDocument(anyhow!(
                        "Plan is {:?}. Reload before continuing",
                        record.plan.status
                    )));
                }
            }
        } else if save {
            catalogue.save(&record).map_err(WriteError::Storage)?;
        }
        let result = if publish {
            if !record.plan.issues.is_empty() || preview.candidates.is_empty() {
                return Err(WriteError::InvalidDocument(anyhow!(
                    "Cannot publish: {}",
                    record.plan.issues.join(" · ")
                )));
            }
            let prior = record.nonce;
            record.nonce = Id::new_v4();
            if record.plan.status == PlanStatus::Draft {
                for (&id, candidate) in &preview.candidates {
                    record.originals.insert(
                        id,
                        Original {
                            source: vault.revisions[&id].source_bytes().to_owned(),
                            after: candidate.doc.revision.digest(),
                        },
                    );
                }
                record.plan.status = PlanStatus::Applied;
            } else {
                record.originals.clear();
                record.plan.status = PlanStatus::Undone;
            }
            stats.changes = record.plan.rows.iter().filter(|r| r.selected).count();
            stats.candidates = preview.candidates.len();
            stats.graph_builds = usize::from(preview.graph.is_some());
            stats.prepare_ns = ns(t);
            record.plan.proof.clear();
            record.plan.conflicts.clear();
            let commit = Commit {
                catalogue,
                prior,
                record,
            };
            publication::publish(
                &lock,
                &vault,
                &preview.guards,
                &preview.candidates,
                &[],
                Some(&commit),
                &mut stats,
            )?;
            self.record_batch(stats);
            commit.record
        } else {
            preview = Preview::default();
            record
        };
        self.committed_with_graph(
            &lock.root,
            preview.candidates.into_values().map(|c| (c.doc, c.parsed)),
            preview.graph,
        );
        drop(vault);
        let observation = self.after_plan(&lock.root, timezone);
        let mut record = result;
        if publish && let Ok(view) = &observation {
            record
                .preview(&view.vault)
                .map_err(WriteError::BatchUncertain)?;
        }
        Ok((record.plan, observation))
    }
}
