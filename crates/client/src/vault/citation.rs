//! A qualified relation endpoint has no independent business identity.
//! Resolution is a fresh observation. It never mutates the saved edge.
use super::*;
use crate::{Right, ScopeId, Session};
use anyhow::{Context, ensure};
use mcbtodo_domain::workspace::{Relation, RelationKind, Scope, WorkItem};
use mcbtodo_protocol::vault::digest;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub target: Id,
    pub binding: Binding,
}

pub enum Resolution {
    Resource(Resource),
    WorkItem(Box<WorkItem>),
    Scope(Scope),
    OtherVault,
    EpochChanged,
    Changed,
    /// Absence of a visible object does not prove deletion.
    Unavailable,
    /// The allowed read budget or scan window did not cover the target.
    Incomplete,
}

impl Address {
    pub fn from_relation(relation: &Relation) -> Option<Self> {
        if relation.kind != RelationKind::Cites {
            return None;
        }
        Some(Self {
            target: relation.target,
            binding: relation.binding.clone()?,
        })
    }

    pub fn check_origin(&self, vault: Id, epoch: Id) -> Option<Resolution> {
        if vault != self.binding.vault {
            Some(Resolution::OtherVault)
        } else if epoch != self.binding.epoch {
            Some(Resolution::EpochChanged)
        } else {
            None
        }
    }

    pub fn follow(origin: &Cursor, target: Id, kind: TargetKind) -> Self {
        Self {
            target,
            binding: Binding {
                vault: origin.root().0,
                epoch: origin.epoch().0,
                kind,
                pin: None,
            },
        }
    }

    pub fn pin_work(origin: &Cursor, item: &WorkItem) -> Result<Self> {
        let mut address = Self::follow(origin, item.id, TargetKind::WorkItem);
        address.binding.pin = Some(digest(&[b"work-v1", &serde_json::to_vec(item)?]));
        Ok(address)
    }

    pub fn pin_scope(origin: &Cursor, scope: &Scope) -> Result<Self> {
        let mut address = Self::follow(origin, scope.id, TargetKind::Scope);
        address.binding.pin = Some(digest(&[b"scope-v1", &serde_json::to_vec(scope)?]));
        Ok(address)
    }

    fn accepts(&self, pin: &str) -> bool {
        self.binding.pin.as_deref().is_none_or(|saved| saved == pin)
    }
}

impl Resource {
    fn fingerprint(&self, version: Id, text: &str) -> String {
        let subject = if matches!(self.selection(), Selection::Live { .. }) {
            self.label.as_bytes()
        } else {
            &[]
        };
        digest(&[
            b"resource-v1",
            version.as_bytes(),
            self.media.as_bytes(),
            subject,
            text.as_bytes(),
        ])
    }

    /// Pin the precise representation shown during review. This only retains
    /// a fingerprint, and cannot reconstruct or recover withdrawn content.
    pub fn pinned(&self, reviewed: &str) -> Result<Address> {
        let (mut address, version) = match self.selection() {
            Selection::Revision {
                origin,
                id,
                revision,
                ..
            } => (
                Address::follow(origin, *id, TargetKind::Resource),
                *revision,
            ),
            Selection::Live { .. } => {
                let address = self.address.clone().context("当前挂载只支持临时取材")?;
                let version = address.target;
                (address, version)
            }
        };
        let (body, pin) = (self.reader)(Intent::Cite)?;
        ensure!(body == reviewed, ClientError::Conflict);
        address.binding.pin = Some(pin.unwrap_or_else(|| self.fingerprint(version, reviewed)));
        Ok(address)
    }

    pub fn follow(&self) -> Result<Address> {
        let Selection::Revision { origin, id, .. } = self.selection() else {
            anyhow::bail!("该来源仅支持固定版本");
        };
        Ok(Address::follow(origin, *id, TargetKind::Resource))
    }

    pub(super) fn verify(self, address: &Address) -> Result<Resolution> {
        if address.binding.pin.is_some() {
            let text = self.read_text()?;
            let version = match self.selection() {
                Selection::Revision { revision, .. } => *revision,
                Selection::Live { .. } => address.target,
            };
            if !address.accepts(&self.fingerprint(version, &text)) {
                return Ok(Resolution::Changed);
            }
            // Re-check every future body read, including Agent dispatch.
            let expected = address.binding.pin.clone().unwrap();
            let prior = self.clone();
            return Ok(Resolution::Resource(Self {
                reader: Arc::new(move |intent| {
                    let (current, pin) = (prior.reader)(intent)?;
                    ensure!(
                        prior.fingerprint(version, &current) == expected,
                        ClientError::Conflict
                    );
                    Ok((current, pin))
                }),
                ..self
            }));
        }
        Ok(Resolution::Resource(self))
    }
}

impl Session {
    pub(super) fn resolve_native(&self, address: &Address) -> Result<Resolution> {
        let identity = self.identity()?;
        let origin = identity.cursor();
        if let Some(state) = address.check_origin(origin.root().0, origin.epoch().0) {
            return Ok(state);
        }
        let id = address.target;
        if address.binding.kind == TargetKind::Resource && identity.session().is_some() {
            ensure!(identity.has(Right::Notes), ClientError::PermissionDenied);
            let notes = self.notes()?;
            let Some(note) = notes.notes.iter().find(|row| row.resource == id) else {
                return Ok(if notes.omitted > 0 {
                    Resolution::Incomplete
                } else {
                    Resolution::Unavailable
                });
            };
            if note.text.is_none() {
                return Ok(Resolution::Incomplete);
            }
            return self
                .resource(
                    &self.cursor(notes.cursor, None)?,
                    self.scope(),
                    id,
                    note.revision,
                    id.to_string(),
                    "text/markdown".into(),
                )
                .verify(address);
        }
        ensure!(identity.has(Right::Read), ClientError::PermissionDenied);
        let env = self.inventory(TimeZone::UTC, crate::Utc::now().date_naive())?;
        let visible = self.cursor(env.cursor, None)?;
        match address.binding.kind {
            TargetKind::Resource => {
                let Some(row) = env.resources.into_iter().find(|r| r.id == id) else {
                    return Ok(Resolution::Unavailable);
                };
                self.resource(
                    &visible,
                    ScopeId(row.home),
                    row.id,
                    row.revision,
                    env.labels
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| id.to_string()),
                    row.media,
                )
                .verify(address)
            }
            TargetKind::WorkItem => {
                let Some(item) = env.items.into_iter().find(|r| r.id == id) else {
                    return Ok(Resolution::Unavailable);
                };
                if !address.accepts(&digest(&[b"work-v1", &serde_json::to_vec(&item)?])) {
                    return Ok(Resolution::Changed);
                }
                Ok(Resolution::WorkItem(Box::new(item)))
            }
            TargetKind::Scope => {
                let Some(scope) = env.scopes.into_iter().find(|r| r.id == id) else {
                    return Ok(Resolution::Unavailable);
                };
                if !address.accepts(&digest(&[b"scope-v1", &serde_json::to_vec(&scope)?])) {
                    return Ok(Resolution::Changed);
                }
                Ok(Resolution::Scope(scope))
            }
        }
    }
}
