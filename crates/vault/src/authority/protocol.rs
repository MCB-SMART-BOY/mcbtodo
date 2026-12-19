//! Business documents are the input. Typed columns and digests are always
//! derived or checked here, never accepted as a second source of truth.
use super::*;
use crate::{Kind, Metadata, coverage, document};
use std::collections::BTreeSet;

impl Document {
    pub fn from_source(path: String, source: String) -> Result<Self> {
        let parsed = document::parse(&source)?;
        Self::decoded(path, source, &parsed)
    }

    fn decoded(path: String, source: String, (title, data): &document::Parsed) -> Result<Self> {
        ensure!(
            !path.contains(['\\', '\0'])
                && path
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != ".."),
            "invalid relative document path"
        );
        let (id, kind) = data.identity();
        ensure!(!id.is_nil(), "nil document identity");
        ensure!(
            coverage::expected_kind(coverage::layout(&path, &mut [""; 5])) == Some(kind),
            "document type or path mismatch: {path}"
        );
        let (status, dependencies) = match data {
            Metadata::Task(t) => (Some(t.status.as_str().to_owned()), vec![]),
            Metadata::Unit(u) => (
                Some(
                    mcbtodo_domain::WorkItemStatus::from(u.status)
                        .as_str()
                        .to_owned(),
                ),
                u.depends_on.clone(),
            ),
            Metadata::WorkItem(w) => (Some(w.status.as_str().to_owned()), w.depends_on.clone()),
            _ => (None, vec![]),
        };
        let (parent, project) = match data {
            Metadata::WorkItem(w) => (w.parent_id, w.project_id),
            _ => (None, None),
        };
        let kind = match kind {
            Kind::Project => "project",
            Kind::Task => "task",
            Kind::WorkItem => "work-item",
            Kind::Unit => "work-unit",
            Kind::Event => "calendar-event",
            Kind::Reminder => "reminder",
            Kind::Inbox => "inbox",
            Kind::WorkSchedule => "work-schedule",
            Kind::TimeBlock => "time-block",
        }
        .to_owned();
        // A move to another file is a change even if the bytes agree.
        let mut hasher = blake3::Hasher::new_derive_key("mcbtodo authority document 1");
        hasher
            .update(path.as_bytes())
            .update(&[0])
            .update(source.as_bytes());
        Ok(Self {
            id,
            path,
            kind,
            title: title.clone(),
            status,
            dependencies,
            parent,
            project,
            source,
            digest: hasher.finalize().to_hex().to_string(),
        })
    }

    fn checked(&self) -> Result<document::Parsed> {
        let parsed = document::parse(&self.source)?;
        ensure!(
            *self == Self::decoded(self.path.clone(), self.source.clone(), &parsed)?,
            "inconsistent typed document {}",
            self.id
        );
        Ok(parsed)
    }
}

fn digest<T: Serialize>(data: &T) -> Result<Hash> {
    Ok(hash(&serde_json::to_vec(data)?))
}

impl Request {
    /// Deterministic candidate for building the next request in a group.
    /// No decision has been made until submit returns or recovery finds it.
    pub fn receipt(&self) -> Result<Receipt> {
        let version = self
            .parent
            .version
            .checked_add(1)
            .filter(|v| *v <= i64::MAX as u64)
            .context("version exhausted")?;
        let mut receipt = Receipt {
            id: self.id,
            fingerprint: digest(self)?,
            parent_digest: self.parent.digest.clone(),
            cursor: Cursor {
                identity: self.parent.identity,
                version,
                digest: String::new(),
            },
            events: self.events.iter().map(|e| e.id).collect(),
        };
        receipt.cursor.digest = receipt.seal()?;
        Ok(receipt)
    }
}

impl Receipt {
    fn seal(&self) -> Result<Hash> {
        digest(&(
            "mcbtodo/authority/1",
            self.cursor.identity,
            self.cursor.version,
            &self.parent_digest,
            self.id,
            &self.fingerprint,
            &self.events,
        ))
    }
}

impl Commit {
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.request.receipt()? == self.receipt,
            "commit digest mismatch"
        );
        Ok(())
    }
}

impl State {
    pub(super) fn initial(
        identity: Identity,
        documents: Vec<Document>,
        events: BTreeMap<Id, Event>,
        prior_events: &[Id],
    ) -> Result<Self> {
        let mut docs = BTreeMap::new();
        for doc in documents {
            ensure!(docs.insert(doc.id, doc).is_none(), "duplicate document");
        }
        let head = Cursor {
            identity,
            version: 0,
            digest: Self::genesis(identity, &docs, &events, prior_events)?,
        };
        let state = Self {
            head,
            documents: docs,
            requests: BTreeMap::new(),
            events,
        };
        state.validate_chain(&state.head, prior_events)?;
        Ok(state)
    }

    fn genesis(
        identity: Identity,
        documents: &BTreeMap<Id, Document>,
        events: &BTreeMap<Id, Event>,
        prior_events: &[Id],
    ) -> Result<Hash> {
        digest(&(
            "mcbtodo/authority/genesis/1",
            identity,
            documents,
            events,
            prior_events,
        ))
    }

    pub(super) fn vault(&self, timezone: chrono_tz::Tz) -> Result<crate::Vault> {
        let mut docs = crate::Documents::default();
        let mut paths = BTreeSet::new();
        for (&key, doc) in &self.documents {
            ensure!(
                doc.id == key && paths.insert(&doc.path),
                "duplicate path or wrong document identity"
            );
            let parsed = doc.checked()?;
            docs.insert(
                Path::new(&doc.path),
                parsed.1.identity().1,
                crate::Revision::from_source(doc.source.clone()),
                parsed,
            )?;
        }
        docs.build(timezone, Some(self.head.identity.workspace.to_string()))
    }

    pub(super) fn validate_manifest(&self, manifest: &Manifest) -> Result<Vec<Id>> {
        self.validate_chain(&manifest.initial, &manifest.prior_events)
    }

    fn validate_chain(&self, initial: &Cursor, prior_events: &[Id]) -> Result<Vec<Id>> {
        let identity = self.head.identity;
        ensure!(identity == initial.identity, "unexpected store identity");
        ensure!(
            !identity.workspace.is_nil() && !identity.epoch.is_nil(),
            "missing workspace or epoch"
        );
        ensure!(
            self.head.version == self.requests.len() as u64,
            "request count mismatch"
        );
        if self.head.version == 0 {
            ensure!(
                self.head.digest
                    == Self::genesis(identity, &self.documents, &self.events, prior_events)?,
                "genesis digest mismatch"
            );
        }
        let mut by_version = vec![None; self.requests.len()];
        for (id, r) in &self.requests {
            ensure!(
                *id == r.id
                    && !id.is_nil()
                    && r.cursor.identity == identity
                    && r.cursor.digest == r.seal()?
                    && (1..=self.head.version).contains(&r.cursor.version),
                "invalid receipt {id}"
            );
            ensure!(
                by_version[r.cursor.version as usize - 1]
                    .replace(r)
                    .is_none(),
                "duplicate receipt version"
            );
        }
        let mut digest = &self.head.digest;
        let mut seen = BTreeSet::new();
        let mut order = Vec::with_capacity(by_version.len());
        for r in by_version.into_iter().rev() {
            let r = r.context("missing version")?;
            order.push(r.id);
            ensure!(&r.cursor.digest == digest, "broken version chain");
            digest = &r.parent_digest;
            for id in &r.events {
                ensure!(
                    seen.insert(id) && self.events.contains_key(id),
                    "missing or repeated event"
                );
            }
        }
        order.reverse();
        ensure!(digest == &initial.digest, "wrong genesis");
        for id in prior_events {
            ensure!(
                seen.insert(id) && self.events.contains_key(id),
                "missing or repeated prior event"
            );
        }
        ensure!(seen.len() == self.events.len(), "orphan event");
        for (id, event) in &self.events {
            ensure!(
                event.id == *id
                    && !id.is_nil()
                    && !event.document.is_nil()
                    && !event.kind.is_empty(),
                "invalid stored event"
            );
        }
        self.vault(chrono_tz::UTC)?;
        Ok(order)
    }

    pub(super) fn replay(&mut self, commit: &Commit) -> Result<()> {
        commit.validate()?;
        let mut undo = Vec::new();
        self.apply(commit, &mut undo)
    }

    // On failure submit restores the touched keys in reverse order. A replay
    // failure during open discards the entire tentative instance.
    pub(super) fn apply(
        &mut self,
        commit: &Commit,
        undo: &mut Vec<(Id, Option<Document>)>,
    ) -> Result<()> {
        let req = &commit.request;
        ensure!(
            req.parent == self.head,
            "wrong workspace, epoch, parent version or digest"
        );
        ensure!(
            !req.id.is_nil() && !self.requests.contains_key(&req.id),
            "duplicate request"
        );
        ensure!(
            req.origin != Origin::External || self.head.identity.mode == Mode::Open,
            "external edit in a managed workspace"
        );
        ensure!(!req.changes.is_empty(), "empty change set");
        let mut touched = BTreeSet::new();
        let mut structural = false;
        let mut edges = false;
        for change in &req.changes {
            let id = change.id;
            ensure!(touched.insert(id), "duplicate document change {id}");
            let old = self.documents.get(&id);
            ensure!(
                old.map(|d| &d.digest) == change.before.as_ref(),
                "stale document {id}"
            );
            ensure!(
                change.before.as_ref() != change.after.as_ref().map(|d| &d.digest),
                "no effective change {id}"
            );
            let previous = if let Some(new) = &change.after {
                ensure!(new.id == id, "changed identity");
                new.checked()?;
                if let Some(prev) = old
                    && prev.kind == "work-item"
                    && new.kind == "work-item"
                    && prev.path == new.path
                    && prev.parent == new.parent
                    && prev.project == new.project
                {
                    edges |= prev.dependencies != new.dependencies;
                } else {
                    structural = true;
                }
                self.documents.insert(id, new.clone())
            } else {
                structural = true;
                self.documents.remove(&id)
            };
            undo.push((id, previous));
        }
        // Validate the final graph of this business request, never a prefix.
        if structural {
            self.vault(chrono_tz::UTC)?;
        } else if edges {
            // The typed projection is sufficient for a pure edge edit.
            mcbtodo_domain::validate_work_item_dependencies(
                self.documents
                    .values()
                    .filter(|d| d.status.is_some())
                    .map(|d| (d.id, d.dependencies.clone())),
            )?;
        }
        let mut ids = BTreeSet::new();
        for event in &req.events {
            ensure!(
                !event.id.is_nil()
                    && event.kind != markdown::IMPORTED_COMPLETION
                    && !event.kind.trim().is_empty()
                    && touched.contains(&event.document)
                    && ids.insert(event.id)
                    && !self.events.contains_key(&event.id),
                "invalid or repeated event {}",
                event.id
            );
        }
        self.events
            .extend(req.events.iter().map(|e| (e.id, e.clone())));
        self.requests.insert(req.id, commit.receipt.clone());
        self.head = commit.receipt.cursor.clone();
        Ok(())
    }
}
