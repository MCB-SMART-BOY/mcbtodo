//! One-way, reviewable imports. Keep an independent projection cursor with
//! each Markdown checkout, advancing it only after verifying the whole image.
use super::*;
use crate::{coverage, projection};
use mcbtodo_storage_sqlite::completion_journal::CompletionJournal;
use std::collections::BTreeSet;

pub(super) const IMPORTED_COMPLETION: &str = "work-unit-completed";
struct Capture {
    workspace: Option<Id>,
    docs: BTreeMap<Id, Document>,
    history: Vec<Event>,
}

fn history(root: &Path) -> Result<Vec<Event>> {
    let mut events = Vec::new();
    CompletionJournal::inspect_snapshot(root, |entry| {
        ensure!(
            !entry.pending,
            "finish pending completions before importing"
        );
        let event = &entry.record.event;
        events.push(Event {
            id: event.event_id,
            document: event.work_unit_id,
            kind: IMPORTED_COMPLETION.into(),
            payload: serde_json::to_string(&entry)?,
        });
        Ok(())
    })?;
    Ok(events)
}

fn capture(root: &Path) -> Result<Capture> {
    let lock = projection::read_lock(root, true)?;
    let scan = || coverage::scan_local(root, &mut Default::default());
    let input = scan()?;
    let events = history(root)?;
    // Editors need not honor Vault locks. This detects observable races,
    // without claiming a physical snapshot of arbitrary external writes.
    ensure!(
        input == scan()? && events == history(root)?,
        "unstable Markdown input"
    );
    projection::verify_read_lock(root, lock.as_ref())?;
    let workspace = input.vault_id.as_deref().map(Id::parse_str).transpose()?;
    let mut docs = BTreeMap::new();
    for (path, (_, revision)) in input.files {
        let relative = path
            .strip_prefix(root)?
            .to_str()
            .context("non-UTF-8 document path")?;
        let d = Document::from_source(relative.to_owned(), revision.source_bytes().to_owned())
            .with_context(|| format!("importing {relative}"))?;
        ensure!(
            docs.insert(d.id, d).is_none(),
            "duplicate identity at {relative}"
        );
    }
    Ok(Capture {
        workspace,
        docs,
        history: events,
    })
}

impl Authority {
    /// Import supported business files and settled completion facts, leaving
    /// the input in place. This is not a device backup or a live cutover.
    pub fn import(root: &Path, dir: &Path, engine: Engine, mode: Mode) -> Result<Self> {
        let root = root.canonicalize()?;
        let parent = dir.parent().context("missing destination parent")?;
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        ensure!(
            !parent.canonicalize()?.starts_with(&root),
            "authority must be outside the source Vault"
        );
        let input = capture(&root)?;
        ensure!(
            input.workspace.is_some() || mode == Mode::Managed,
            "open editing requires .mcbtodo-vault.json with a vault_id"
        );
        Self::seed(
            dir,
            engine,
            Identity {
                workspace: input.workspace.unwrap_or_else(Id::new_v4),
                epoch: Id::new_v4(),
                mode,
            },
            input.docs.into_values().collect(),
            input.history,
        )
    }

    /// Three-way comparison at document granularity. Reconstruct only the
    /// old digests touched since the caller's last verified projection.
    /// Concurrent changes to one document require explicit resolution.
    pub fn preview_external(
        &mut self,
        root: &Path,
        base: &Cursor,
        id: Id,
    ) -> Result<Option<Request>> {
        self.ready()?;
        self.verify_cursor(base)?;
        ensure!(
            self.head().identity.mode == Mode::Open,
            "managed workspace rejects external edits"
        );
        ensure!(
            base.version >= self.floor,
            "projection base expired; compare a fresh snapshot"
        );
        ensure!(
            !id.is_nil() && self.receipt(id).is_none(),
            "expected a fresh request ID"
        );
        let mut input = capture(&root.canonicalize()?)?;
        ensure!(
            input.workspace == Some(self.head().identity.workspace),
            "different Markdown workspace"
        );
        let imported = self
            .manifest
            .prior_events
            .iter()
            .map(|id| &self.state.events[id])
            .filter(|e| e.kind == IMPORTED_COMPLETION);
        ensure!(
            imported.eq(&input.history),
            "completion journal changed; reconcile history separately"
        );
        let mut original = BTreeMap::new();
        let mut cursor = base.clone();
        while cursor != *self.head() {
            let Page::Delta(commits) = self.read(&cursor, 256)? else {
                anyhow::bail!("projection base expired")
            };
            for commit in commits {
                for change in commit.request.changes {
                    original.entry(change.id).or_insert(change.before);
                }
                cursor = commit.receipt.cursor;
            }
        }
        let mut changes = vec![];
        let ids = self
            .documents()
            .keys()
            .chain(input.docs.keys())
            .chain(original.keys())
            .copied()
            .collect::<BTreeSet<_>>();
        for key in ids {
            let current = self.documents().get(&key).map(|d| &d.digest);
            let prior = original.get(&key).map_or(current, Option::as_ref);
            let disk = input.docs.get(&key).map(|d| &d.digest);
            if disk == current || disk == prior {
                continue;
            }
            ensure!(
                current == prior,
                "concurrent changes to {key}; keep both images and resolve explicitly"
            );
            changes.push(Change {
                id: key,
                before: current.cloned(),
                after: input.docs.remove(&key),
            });
        }
        if changes.is_empty() {
            return Ok(None);
        }
        let request = Request {
            id,
            parent: self.head().clone(),
            origin: Origin::External,
            changes,
            events: vec![],
        };
        // Validate the resulting combination of changes before presenting it.
        let mut candidate = State {
            head: request.parent.clone(),
            documents: self.documents().clone(),
            requests: BTreeMap::new(),
            events: BTreeMap::new(),
        };
        candidate.apply(
            &Commit {
                receipt: request.receipt()?,
                request: request.clone(),
            },
            &mut vec![],
        )?;
        Ok(Some(request))
    }
}
