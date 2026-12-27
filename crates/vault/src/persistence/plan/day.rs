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

// During restore the final path does not exist yet. Read the identity
// (including the absence of one) from the staged Vault.
pub(in crate::persistence) fn scope(root: &Path, identity: Option<&str>) -> String {
    let mut digest = Sha256::new();
    digest.update(root.as_os_str().as_encoded_bytes());
    digest.update([0]);
    if let Some(id) = identity {
        digest.update(id);
    }
    hex::encode(digest.finalize())
}

fn valid_source(source: &str) -> bool {
    matches!(source, "MCP" | "CLI" | "TUI" | "GUI")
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
        let proof = hash(&serde_json::to_string(&(
            self.nonce,
            vault.timezone(),
            self.plan.approval(),
            &preview.signature,
            &preview.overlaps,
        ))?);
        self.plan.proof = proof;
        Ok(preview)
    }
}

// A plan may legitimately refer to stale, excluded or deleted work. Validate
// its internal constraints here. The next preview checks the live documents.
#[cfg(unix)]
impl Record {
    fn validate_backup(&mut self, id: Id) -> Result<()> {
        let plan = &mut self.plan;
        ensure!(
            plan.id == id && valid_source(&plan.source),
            "invalid plan identity"
        );
        ensure!(
            (1..=MAX_PLAN_ROWS).contains(&plan.rows.len()),
            "invalid plan size"
        );
        ensure!(
            (plan.status == PlanStatus::Applied) == !self.originals.is_empty(),
            "plan status does not match its undo history"
        );
        let mut originals = BTreeSet::new();
        for row in &mut plan.rows {
            let (name, revision) = prepare::target(&mut row.edit)?;
            let revision = revision.as_deref().context("missing plan revision")?;
            ensure!(
                *name == row.id.to_string() && daily_state::is_digest(revision),
                "invalid plan target"
            );
            if row.selected
                && let Some(original) = self.originals.get(&row.id)
            {
                daily_state::validate_preimage(
                    row.id,
                    &original.source,
                    revision,
                    &original.after,
                )?;
                originals.insert(row.id);
            }
            match &row.edit {
                Edit::Dependency { prerequisite, .. } => {
                    ensure!(
                        *prerequisite == prerequisite.parse::<Id>()?.to_string(),
                        "invalid dependency"
                    );
                }
                Edit::Schedule {
                    start,
                    end,
                    preview,
                    ..
                } => {
                    ensure!(!preview, "preview in saved plan");
                    mcbtodo_domain::edit::parse_block(start, end, self.timezone)
                        .map_err(anyhow::Error::msg)?;
                }
                Edit::Rename { title, .. } => {
                    ensure!(
                        !title.trim().is_empty() && !title.chars().any(char::is_control),
                        "invalid plan title"
                    );
                }
                _ => {}
            }
        }
        ensure!(
            originals.len() == self.originals.len(),
            "unrelated undo history in plan"
        );
        Ok(())
    }
}

#[cfg(unix)]
pub(in crate::persistence) fn export_plan(
    id: Id,
    modified: std::time::SystemTime,
    raw: &str,
) -> Result<String> {
    let json = raw.splitn(3, '\n').nth(2).context("incomplete plan")?;
    let mut record: Record = serde_json::from_str(json)?;
    // Recompute both checksums and the list summary from the record itself.
    ensure!(
        catalogue::encode(&record, Some(record.plan.summary()))? == raw,
        "damaged day plan"
    );
    record.validate_backup(id)?;
    // Approval belongs to one live preview. Never transfer it to another device.
    record.nonce = Id::nil();
    record.plan.proof.clear();
    Ok(serde_json::to_string(&(modified, record))?)
}

#[cfg(unix)]
pub(in crate::persistence) fn import_plan(
    id: Id,
    raw: &str,
) -> Result<(std::time::SystemTime, String)> {
    let (modified, mut record): (std::time::SystemTime, Record) = serde_json::from_str(raw)?;
    ensure!(
        record.nonce.is_nil() && record.plan.proof.is_empty(),
        "unexpected plan approval"
    );
    ensure!(
        serde_json::to_string(&(modified, &record))? == raw,
        "invalid plan encoding"
    );
    record.validate_backup(id)?;
    record.nonce = Id::new_v4();
    Ok((
        modified,
        catalogue::encode(&record, Some(record.plan.summary()))?,
    ))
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
            PlanRequest::DraftFromNotes { .. } => {
                return Err(WriteError::InvalidDocument(anyhow!(
                    "scope notes require a workspace"
                )));
            }
            PlanRequest::Draft { source, edits } => {
                if !valid_source(source) {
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
                    basis: None,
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
        // Undo reviews current prerequisite titles. Keep the approved labels
        // in history once the proof has been computed.
        let approved = matches!(action, PlanRequest::Undo { .. }).then(|| record.plan.rows.clone());
        let mut preview = record
            .preview(&vault)
            .map_err(WriteError::InvalidDocument)?;
        if let Some(rows) = approved {
            record.plan.rows = rows;
        }
        let mut publish = false;
        if let Some(expected) = proof {
            if &record.plan.proof != expected {
                return Err(WriteError::StalePlanProof { id: record.plan.id });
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
        let mut receipt = None;
        let result = if publish {
            if !record.plan.issues.is_empty() || preview.candidates.is_empty() {
                return Err(WriteError::InvalidDocument(anyhow!(
                    "Cannot publish a blocked plan"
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
            if let Some(plan) = &preview.graph {
                stats.topology(plan);
                stats.graph_ns = preview.graph_ns;
            }
            stats.prepare_ns = ns(t).saturating_sub(stats.graph_ns);
            record.plan.proof.clear();
            record.plan.conflicts.clear();
            let commit = Commit {
                catalogue,
                prior,
                record,
            };
            receipt = publication::publish(
                &lock,
                &vault,
                &preview.guards,
                &preview.candidates,
                publication::Operation::Day(&commit),
                &mut stats,
            )?;
            self.record_batch(stats);
            commit.record
        } else {
            preview = Preview::default();
            record
        };
        self.committed_plan(
            &lock.root,
            preview.candidates.into_values().map(|c| (c.doc, c.parsed)),
            preview.graph.map(crate::session::PendingGraph::Edit),
            receipt,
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
