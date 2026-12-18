//! The editable Vault journal contains no private plan path. Bind its exact
//! bytes to the approved decision before any document may be replaced.
use super::*;
use serde::de::DeserializeOwned;
use std::io::{BufRead, BufReader};

fn write(path: &Path, value: &impl Serialize, summary: Option<PlanSummary>) -> Result<()> {
    let dir = path.parent().unwrap();
    let text = serde_json::to_string(value)?;
    let mut contents = String::new();
    if let Some(summary) = summary {
        let line = serde_json::to_string(&summary)?;
        contents = format!("{} {line}\n", hash(&line));
    }
    contents.push_str(&hash(&text));
    contents.push('\n');
    contents.push_str(&text);
    stage(dir, &contents, None)?.persist(path)?;
    sync_directory(open_directory(dir)?)?;
    Ok(())
}
fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    ensure!(fs::symlink_metadata(path)?.is_file(), "invalid plan record");
    let bytes = fs::read_to_string(path)?;
    let bytes = if path.extension().is_some_and(|e| e == "json") {
        bytes.split_once('\n').context("missing plan summary")?.1
    } else {
        &bytes
    };
    let (sum, text) = bytes.split_once('\n').context("missing plan checksum")?;
    ensure!(sum == hash(text), "damaged plan record");
    Ok(serde_json::from_str(text)?)
}

pub(super) struct Catalogue(pub PathBuf);
impl Catalogue {
    pub(super) fn open(session: &VaultSession, root: &Path) -> Result<Self> {
        let state = session
            .plan_state
            .as_deref()
            .context("day plans require private daemon state")?;
        let base = state.join("day-plans");
        let mut digest = Sha256::new();
        digest.update(root.as_os_str().as_encoded_bytes());
        digest.update([0]);
        if let Some(id) = crate::projection::read_optional_vault_id(root)? {
            digest.update(id);
        }
        let dir = base.join(hex::encode(digest.finalize()));
        ensure_subdirectory(state, &base)?;
        ensure_subdirectory(&base, &dir)?;
        Ok(Self(dir))
    }
    fn path(&self, id: Id) -> PathBuf {
        self.0.join(format!("{id}.json"))
    }
    pub(super) fn load(&self, id: Id) -> Result<Record> {
        let record: Record =
            read(&self.path(id)).with_context(|| format!("opening day plan {id}"))?;
        ensure!(record.plan.id == id, "plan identity changed");
        Ok(record)
    }
    pub(super) fn save(&self, record: &Record) -> Result<()> {
        write(
            &self.path(record.plan.id),
            record,
            Some(record.plan.summary()),
        )
    }
    pub(super) fn list(&self) -> Result<Vec<PlanSummary>> {
        let mut entries = vec![];
        for file in fs::read_dir(&self.0)? {
            let file = file?;
            let Some(id) = file
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|s| s.parse::<Id>().ok())
            else {
                continue;
            };
            entries.push((file.metadata()?.modified()?, id));
        }
        entries.sort_unstable();
        entries
            .iter()
            .rev()
            .take(50)
            .map(|&(_, id)| {
                // Polling the list must not read Markdown preimages. A full
                // preview and its digest are always required before acting.
                let path = self.path(id);
                ensure!(
                    fs::symlink_metadata(&path)?.is_file(),
                    "invalid plan record"
                );
                let mut line = String::new();
                BufReader::with_capacity(512, File::open(path)?).read_line(&mut line)?;
                let (sum, json) = line
                    .trim_end()
                    .split_once(' ')
                    .context("missing plan summary")?;
                ensure!(sum == hash(json), "damaged plan summary");
                let summary: PlanSummary = serde_json::from_str(json)?;
                ensure!(summary.id == id, "plan identity changed");
                Ok(summary)
            })
            .collect()
    }
}

#[derive(Serialize, Deserialize)]
struct Prepared {
    journal: String,
    prior: Id,
    record: Record,
    images: BTreeMap<Id, String>,
}
pub(in crate::persistence::plan) struct Commit {
    pub(super) catalogue: Catalogue,
    pub(super) prior: Id,
    pub(super) record: Record,
}
impl Commit {
    pub(in crate::persistence::plan) fn id(&self) -> Id {
        self.record.plan.id
    }
    fn pending(&self) -> PathBuf {
        self.catalogue.0.join("publishing")
    }
    pub(in crate::persistence::plan) fn prepare(
        &self,
        journal: &str,
        changes: &BTreeMap<Id, Candidate>,
    ) -> Result<()> {
        let pending = Prepared {
            journal: hash(journal),
            prior: self.prior,
            record: self.record.clone(),
            images: changes
                .iter()
                .map(|(&id, c)| (id, c.doc.revision.source_bytes().to_owned()))
                .collect(),
        };
        write(&self.pending(), &pending, None)
    }
    pub(in crate::persistence::plan) fn recover(
        session: Option<&VaultSession>,
        root: &Path,
        id: Id,
        journal: &str,
    ) -> Result<(Self, BTreeMap<Id, String>)> {
        let catalogue = Catalogue::open(
            session.context("recover with the owning daemon's state")?,
            root,
        )?;
        let pending: Prepared = read(&catalogue.0.join("publishing"))?;
        ensure!(
            pending.journal == hash(journal) && pending.record.plan.id == id,
            "private decision does not match the pending journal"
        );
        let commit = Self {
            catalogue,
            prior: pending.prior,
            record: pending.record,
        };
        commit.check_prior()?;
        Ok((commit, pending.images))
    }
    fn check_prior(&self) -> Result<()> {
        let current = self.catalogue.load(self.id())?;
        ensure!(
            current.nonce == self.prior || current.nonce == self.record.nonce,
            "the plan changed during recovery"
        );
        Ok(())
    }
    pub(in crate::persistence::plan) fn finish(&self) -> Result<()> {
        self.check_prior()?;
        self.catalogue.save(&self.record)
    }
    pub(in crate::persistence::plan) fn cleanup(&self) {
        if let Err(e) = fs::remove_file(self.pending()) {
            eprintln!("cleaning up published day plan: {e}");
        }
    }
}
