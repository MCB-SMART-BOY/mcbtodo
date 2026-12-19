//! One guarded preimage per UUID in private local state. A prepared record
//! only applies to its exact postimage. Never remove completion events.
use super::*;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Mutex};

#[derive(Debug, Default)]
pub(crate) struct History {
    state: Option<PathBuf>,
    memory: Mutex<BTreeMap<(PathBuf, Id), String>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    after: String,
    before: String,
    source: String,
}

pub(super) fn scope(root: &Path) -> String {
    blake3::hash(root.as_os_str().as_encoded_bytes()).to_string()
}

#[cfg(unix)]
pub(super) fn validate_backup(id: Id, raw: &str) -> Result<()> {
    let record: Record = serde_json::from_str(raw)?;
    daily_state::validate_preimage(id, &record.source, &record.before, &record.after)
}

impl History {
    pub(crate) fn persistent(state: PathBuf) -> Self {
        Self {
            state: Some(state),
            ..Self::default()
        }
    }

    fn path(&self, root: &Path, id: Id, write: bool) -> Result<Option<PathBuf>> {
        let Some(state) = &self.state else {
            return Ok(None);
        };
        check_directory(state)?;
        let dir = state.join("daily-undo");
        if write {
            ensure_subdirectory(state, &dir)?;
        } else if dir.try_exists()? {
            check_directory(&dir)?;
        }
        let scope = scope(root);
        Ok(Some(dir.join(format!("{scope}-{id}.json"))))
    }

    pub(super) fn save(
        &self,
        root: &Path,
        id: Id,
        before: &Revision,
        after: &Revision,
    ) -> Result<(), WriteError> {
        self.put(
            root,
            id,
            Some(
                serde_json::to_string(&Record {
                    after: after.digest(),
                    before: before.digest(),
                    source: before.source_bytes().into(),
                })
                .expect("serializable undo record"),
            ),
        )
        .map_err(WriteError::Storage)
    }

    fn put(&self, root: &Path, id: Id, data: Option<String>) -> Result<()> {
        if let Some(path) = self.path(root, id, data.is_some())? {
            let dir = path.parent().unwrap();
            if let Some(data) = data {
                stage(dir, &data, None)?.persist(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
            sync_directory(open_directory(dir)?)?;
        } else {
            let mut map = self.memory.lock().expect("history");
            if let Some(data) = data {
                map.insert((root.into(), id), data);
            } else {
                map.remove(&(root.into(), id));
            }
        }
        Ok(())
    }

    pub(super) fn consume(&self, root: &Path, id: Id) {
        // The restored bytes already invalidate the record even if cleanup fails.
        if let Err(error) = self.put(root, id, None) {
            eprintln!("cleanup of consumed undo for {id}: {error}");
        }
    }

    pub(super) fn read(
        &self,
        root: &Path,
        id: Id,
        current: &Revision,
    ) -> Result<document::Rendered, WriteError> {
        let raw = if let Some(path) = self.path(root, id, false).map_err(WriteError::Storage)? {
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() => Some(
                    fs::read_to_string(path).map_err(|e| WriteError::InvalidDocument(e.into()))?,
                ),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                _ => {
                    return Err(WriteError::InvalidDocument(anyhow!(
                        "unreadable undo record"
                    )));
                }
            }
        } else {
            self.memory
                .lock()
                .expect("history")
                .get(&(root.into(), id))
                .cloned()
        };
        let raw = raw.ok_or_else(|| {
            WriteError::InvalidDocument(anyhow!("No single edit to undo for this work"))
        })?;
        let record: Record = serde_json::from_str(&raw)
            .map_err(|_| WriteError::InvalidDocument(anyhow!("Damaged undo record")))?;
        if current.digest() != record.after {
            return Err(WriteError::StaleRevision { id });
        }
        if hex::encode(Sha256::digest(record.source.as_bytes())) != record.before {
            return Err(WriteError::InvalidDocument(anyhow!(
                "Damaged undo preimage"
            )));
        }
        let parsed = document::parse(&record.source).map_err(WriteError::InvalidDocument)?;
        Ok((record.source, parsed))
    }
}

pub(super) fn describe(
    vault: &Vault,
    id: Id,
    old: &WorkUnit,
    title: &str,
) -> Result<mcbtodo_domain::Restore, WriteError> {
    use mcbtodo_domain::Restore;
    let doc = &vault.units[&id];
    let current = &doc.data;
    let invalid = || WriteError::InvalidDocument(anyhow!("Unrecognized edit in undo history"));
    let mut expected = current.clone();
    let change = if doc.title != title {
        Restore::Title {
            title: title.into(),
        }
    } else if old.status != current.status {
        expected.status = old.status;
        Restore::Status { status: old.status }
    } else if current.deadline != old.deadline {
        expected.deadline = old.deadline;
        Restore::Deadline {
            deadline: old.deadline,
        }
    } else if old.depends_on != current.depends_on {
        let add = old.depends_on.len() > current.depends_on.len();
        let (larger, smaller) = if add {
            (&old.depends_on, &current.depends_on)
        } else {
            (&current.depends_on, &old.depends_on)
        };
        let prerequisite = single_difference(larger, smaller)
            .copied()
            .ok_or_else(invalid)?;
        let dependency = vault
            .work_unit(prerequisite)
            .ok_or(WriteError::WorkUnitNotFound { id: prerequisite })?;
        expected.depends_on.clone_from(&old.depends_on);
        Restore::Dependency {
            prerequisite,
            title: dependency.title.clone(),
            add,
        }
    } else {
        let old_blocks = &old.time_blocks;
        let now = &current.time_blocks;
        let (remove, restore) = match old_blocks.len().cmp(&now.len()) {
            std::cmp::Ordering::Less => (
                Some(single_difference(now, old_blocks).ok_or_else(invalid)?.when),
                None,
            ),
            std::cmp::Ordering::Greater => (
                None,
                Some(single_difference(old_blocks, now).ok_or_else(invalid)?.when),
            ),
            std::cmp::Ordering::Equal => {
                let mut changed = now.iter().zip(old_blocks).filter(|(a, b)| a != b);
                let (a, b) = changed.next().ok_or_else(invalid)?;
                if a.availability != b.availability || changed.next().is_some() {
                    return Err(invalid());
                }
                (Some(a.when), Some(b.when))
            }
        };
        expected.time_blocks.clone_from(old_blocks);
        Restore::Block { remove, restore }
    };
    if expected != *old {
        return Err(invalid());
    }
    Ok(change)
}
fn single_difference<'a, T: PartialEq>(long: &'a [T], short: &[T]) -> Option<&'a T> {
    if long.len() != short.len() + 1 {
        return None;
    }
    let i = long.iter().zip(short).take_while(|(a, b)| a == b).count();
    (long[i + 1..] == short[i..]).then(|| &long[i])
}
