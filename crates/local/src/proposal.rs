//! Typed proposal operations and private file storage.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::{
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
};

use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use mcbtodo_application::proposal::{
    Binding, ProposalCore, ProposalStore, ProposalWrite, ProposalWriter,
};
pub use mcbtodo_application::proposal::{
    Operation, Proposal, ReviewConflict, Status, Submission, SubmissionUnknown,
};
use mcbtodo_domain::Id;
use mcbtodo_platform::WorkspacePaths;
#[cfg(unix)]
use mcbtodo_vault::Vault;
use tempfile::NamedTempFile;

pub const QUEUE_SUPPORTED: bool = cfg!(unix);

/// Queue a typed operation. A repeated request ID with the same operation keeps
/// the original revision and document UUID even after the Vault has changed.
#[cfg(all(test, unix))]
fn enqueue(
    root: &Path,
    timezone: Tz,
    paths: &WorkspacePaths,
    operation: Operation,
    request_id: Option<Id>,
) -> Result<Id> {
    Ok(submit(root, timezone, paths, operation, request_id)?.proposal_id)
}

pub fn submit(
    root: &Path,
    timezone: Tz,
    paths: &WorkspacePaths,
    operation: Operation,
    request_id: Option<Id>,
) -> Result<Submission> {
    let operation = operation.prepare(timezone)?;
    let queue = Queue::open(root, timezone, paths)?;
    queue.core().submit(operation, request_id)
}

pub struct Queue {
    root: PathBuf,
    paths: WorkspacePaths,
    binding: Binding,
    timezone: Tz,
    directory: PathBuf,
}

impl Queue {
    pub fn open(root: &Path, timezone: Tz, paths: &WorkspacePaths) -> Result<Self> {
        ensure!(
            QUEUE_SUPPORTED,
            "the private proposal queue is unavailable on this platform"
        );
        let root = root
            .canonicalize()
            .context("opening the configured Vault")?;
        ensure!(root.is_dir(), "the configured Vault must be a directory");
        let paths = canonical_workspace(paths)?;
        let directory = paths.proposals_dir();
        ensure!(
            !directory.starts_with(&root) && !root.starts_with(&directory),
            "the proposal queue and Vault must be separate directories"
        );
        let default_root = match paths.vault_root().canonicalize() {
            Ok(root) => Some(root),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(error).context("resolving the configured default Vault");
            }
        };
        let binding = if default_root.as_ref() == Some(&root) {
            Binding::Default
        } else {
            Binding::External { path: root.clone() }
        };
        prepare_queue_directory(&directory)?;
        Ok(Self {
            root,
            paths,
            binding,
            timezone,
            directory,
        })
    }

    pub fn list(&self) -> Result<Vec<Proposal>> {
        self.core().list()
    }

    pub fn review(&self, id: Id) -> Result<Proposal> {
        self.core().review(id)
    }

    pub fn reject(&self, id: Id) -> Result<()> {
        self.core().reject(id)
    }

    /// Reject only the exact record displayed by the caller.
    pub fn reject_reviewed(&self, reviewed: &Proposal) -> Result<()> {
        self.core().reject_reviewed(reviewed)
    }

    /// Commit the approved record or replay an existing receipt.
    pub fn apply(&self, reviewed: &Proposal) -> Result<Vec<Id>> {
        self.core().apply(reviewed)
    }

    /// Commit only the exact record displayed and approved by the caller.
    pub fn apply_reviewed(&self, reviewed: &Proposal) -> Result<Vec<Id>> {
        self.core().apply_reviewed(reviewed)
    }

    fn core(&self) -> ProposalCore<'_, FileStore<'_>> {
        ProposalCore::new(
            &self.root,
            &self.paths,
            &self.binding,
            self.timezone,
            self.store(),
        )
    }

    fn store(&self) -> FileStore<'_> {
        FileStore {
            directory: &self.directory,
        }
    }

    #[cfg(all(test, unix))]
    fn path(&self, id: Id) -> PathBuf {
        self.store().path(id)
    }

    #[cfg(all(test, unix))]
    fn enqueue(&self, operation: Operation, request_id: Option<Id>) -> Result<Submission> {
        self.core()
            .submit(operation.prepare(self.timezone)?, request_id)
    }

    #[cfg(all(test, unix))]
    fn edit_record(&self, id: Id, edit: impl FnOnce(&mut serde_json::Value)) -> Proposal {
        let store = self.store();
        let mut writer = store.lock().unwrap();
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(self.path(id)).unwrap()).unwrap();
        edit(&mut value);
        let record: Proposal = serde_json::from_value(value).unwrap();
        record.validate_record(id).unwrap();
        writer.persist(&record, ProposalWrite::Replace).unwrap();
        record
    }
}

#[derive(Clone, Copy)]
struct FileStore<'a> {
    directory: &'a Path,
}

impl FileStore<'_> {
    fn path(&self, id: Id) -> PathBuf {
        self.directory.join(format!("{id}.json"))
    }
}

impl ProposalStore for FileStore<'_> {
    type Writer<'a>
        = FileWriter<'a>
    where
        Self: 'a;

    fn read(&self, id: Id) -> Result<Option<Proposal>> {
        let path = self.path(id);
        match fs::symlink_metadata(&path) {
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| format!("checking {}", path.display()));
            }
        }
        Ok(Some(read_record(&path, id)?.0))
    }

    fn list(&self) -> Result<Vec<Proposal>> {
        let mut records = Vec::new();
        for entry in fs::read_dir(self.directory)? {
            if let Some(id) = record_id(&entry?.path())
                && let Some(record) = self.read(id)?
            {
                records.push(record);
            }
        }
        Ok(records)
    }

    fn lock(&self) -> Result<Self::Writer<'_>> {
        Ok(FileWriter {
            store: *self,
            _lock: lock_queue(self.directory)?,
        })
    }
}

struct FileWriter<'a> {
    store: FileStore<'a>,
    _lock: File,
}

impl ProposalWriter for FileWriter<'_> {
    fn persist(&mut self, record: &Proposal, write: ProposalWrite) -> Result<()> {
        let mut staged = NamedTempFile::new_in(self.store.directory)?;
        serde_json::to_writer(&mut staged, record)?;
        staged.as_file().sync_all()?;
        let path = self.store.path(record.id);
        if matches!(write, ProposalWrite::Replace) {
            staged.persist(path)?;
        } else {
            staged.persist_noclobber(path)?;
        }
        self.sync()
    }

    fn sync(&mut self) -> Result<()> {
        sync_dir(self.store.directory)
    }
}

/// Acquire this before the Vault's writer lock, the order used by proposal
/// apply. Hold both until the Vault and proposal records have been captured.
#[cfg(unix)]
pub fn lock_for_snapshot(paths: &WorkspacePaths) -> Result<ProposalSnapshot> {
    let directory = canonical_workspace(paths)?.proposals_dir();
    prepare_queue_directory(&directory)?;
    let lock = lock_queue(&directory)?;
    Ok(ProposalSnapshot {
        directory,
        _lock: lock,
    })
}

#[cfg(unix)]
pub struct ProposalSnapshot {
    directory: PathBuf,
    _lock: File,
}

#[cfg(unix)]
impl ProposalSnapshot {
    /// Keep the existing review/revision binding, including related graph
    /// documents. Check all timezones for this Vault because migration changes
    /// its Markdown regardless of the queue's selected timezone.
    pub fn check_work_item_migration(
        &self,
        root: &Path,
        default: bool,
        selected: &std::collections::BTreeSet<Id>,
    ) -> Result<()> {
        let binding = if default {
            Binding::Default
        } else {
            Binding::External {
                path: root.to_owned(),
            }
        };
        for entry in fs::read_dir(&self.directory)? {
            let path = entry?.path();
            let Some(id) = record_id(&path) else { continue };
            let (record, _) = read_record(&path, id)?;
            record.check_work_item_migration(&binding, selected)?;
        }
        Ok(())
    }

    /// Copy the exact bytes of portable proposals into a private staging home.
    /// The caller supplies the Vault writer lock for the same source workspace.
    pub fn copy_to(&self, destination: &WorkspacePaths) -> Result<()> {
        let target = destination.proposals_dir();
        for entry in fs::read_dir(&self.directory)? {
            let path = entry?.path();
            let Some(id) = record_id(&path) else {
                continue;
            };
            let (record, bytes) = read_record(&path, id)?;
            if record.is_default_bound() {
                prepare_queue_directory(&target)?;
                let mut staged = NamedTempFile::new_in(&target)?;
                staged.write_all(&bytes)?;
                staged.as_file().sync_all()?;
                staged.persist_noclobber(target.join(format!("{id}.json")))?;
                sync_dir(&target)?;
            }
        }
        Ok(())
    }
}

/// Validate the staged or restored proposal subset without creating state.
#[cfg(unix)]
pub fn validate_snapshot(paths: &WorkspacePaths) -> Result<()> {
    inspect_snapshot(&paths.proposals_dir(), |_| Ok(())).map(drop)
}

/// Inspect the staged default-Vault queue without opening a live Queue.
/// Return None for a missing snapshot and never refresh an approval digest.
#[cfg(unix)]
pub fn audit_work_item_migration(
    state: &Path,
    vault: &Vault,
    blockers: &mut Vec<String>,
) -> Result<Option<usize>> {
    inspect_snapshot(&state.join("proposals"), |record| {
        record.audit_work_item_migration(vault, blockers);
        Ok(())
    })
}

#[cfg(unix)]
fn inspect_snapshot(
    directory: &Path,
    mut visit: impl FnMut(Proposal) -> Result<()>,
) -> Result<Option<usize>> {
    let metadata = match fs::symlink_metadata(directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("checking proposal snapshot directory"),
    };
    ensure!(
        metadata.is_dir(),
        "proposal snapshot must be a real directory"
    );
    verify_private(directory, &metadata)?;
    let mut count = 0;
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let id = record_id(&path)
            .with_context(|| format!("invalid proposal snapshot filename {}", path.display()))?;
        let (record, _) = read_record(&path, id)?;
        ensure!(
            record.is_default_bound(),
            "proposal {id} is not bound to the default Vault"
        );
        visit(record)?;
        count += 1;
    }
    Ok(Some(count))
}

fn canonical_workspace(paths: &WorkspacePaths) -> Result<WorkspacePaths> {
    let state = paths.state_dir();
    let workspace = state.parent().context("locating the workspace directory")?;
    let home = workspace.parent().context("locating the home directory")?;
    Ok(WorkspacePaths::from_home(home.canonicalize()?))
}

fn prepare_queue_directory(directory: &Path) -> Result<()> {
    let state = directory.parent().context("locating the state directory")?;
    let workspace = state.parent().context("locating the workspace directory")?;
    for path in [workspace, state, directory] {
        ensure_private_dir(path)?;
    }
    Ok(())
}

fn record_id(path: &Path) -> Option<Id> {
    let name = path.file_name()?.to_str()?;
    let id = Id::parse_str(name.strip_suffix(".json")?).ok()?;
    (name == format!("{id}.json")).then_some(id)
}

fn read_record(path: &Path, id: Id) -> Result<(Proposal, Vec<u8>)> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_file(),
        "expected a regular proposal file at {}",
        path.display()
    );
    verify_private(path, &metadata)?;
    let bytes = fs::read(path)?;
    let record: Proposal =
        serde_json::from_slice(&bytes).with_context(|| format!("reading proposal {id}"))?;
    record.validate_record(id)?;
    Ok((record, bytes))
}

fn lock_queue(directory: &Path) -> Result<File> {
    let path = directory.join(".lock");
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    let file = match options.open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&path)?;
            ensure!(
                metadata.is_file(),
                "proposal queue lock must be a regular file"
            );
            verify_private(&path, &metadata)?;
            OpenOptions::new().write(true).open(&path)?
        }
        Err(error) => return Err(error).context("opening the proposal queue lock"),
    };
    file.lock().context("locking the proposal queue")?;
    Ok(file)
}

fn ensure_private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    let created = fs::DirBuilder::new().mode(0o700).create(path);
    #[cfg(not(unix))]
    let created = fs::create_dir(path);
    match created {
        Ok(()) => (),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
        Err(error) => return Err(error).with_context(|| format!("creating {}", path.display())),
    }
    let metadata = fs::symlink_metadata(path)?;
    ensure!(
        metadata.is_dir(),
        "expected a real directory at {}",
        path.display()
    );
    verify_private(path, &metadata)?;
    sync_dir(path.parent().context("proposal directory has no parent")?)
}

fn verify_private(_path: &Path, _metadata: &fs::Metadata) -> Result<()> {
    #[cfg(unix)]
    ensure!(
        _metadata.permissions().mode() & 0o077 == 0,
        "{} must deny group and other access",
        _path.display()
    );
    Ok(())
}

#[cfg(unix)]
fn sync_dir(path: &Path) -> Result<()> {
    File::open(path)?
        .sync_all()
        .with_context(|| format!("syncing {}", path.display()))?;
    Ok(())
}

#[cfg(not(unix))]
fn sync_dir(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use mcbtodo_application::graph_diff;
    use mcbtodo_domain::{Availability, time::Deadline};
    use mcbtodo_vault::{SetDeadline, Vault, VaultStore, WriteError};
    use mcbtodo_workflow::{RevisionStore, WorkflowDraft};

    fn result_id(proposal: &Proposal) -> Id {
        serde_json::from_value(serde_json::to_value(proposal).unwrap()["result_id"].clone())
            .unwrap()
    }

    struct FailBeforePersist<'a> {
        file: FileStore<'a>,
        status: Status,
    }

    struct FaultingWriter<'a> {
        file: FileWriter<'a>,
        status: Status,
    }

    impl ProposalStore for FailBeforePersist<'_> {
        type Writer<'a>
            = FaultingWriter<'a>
        where
            Self: 'a;

        fn read(&self, id: Id) -> Result<Option<Proposal>> {
            self.file.read(id)
        }

        fn list(&self) -> Result<Vec<Proposal>> {
            self.file.list()
        }

        fn lock(&self) -> Result<Self::Writer<'_>> {
            Ok(FaultingWriter {
                file: self.file.lock()?,
                status: self.status,
            })
        }
    }

    impl ProposalWriter for FaultingWriter<'_> {
        fn persist(&mut self, proposal: &Proposal, write: ProposalWrite) -> Result<()> {
            ensure!(
                proposal.status != self.status,
                "injected queue publication failure"
            );
            self.file.persist(proposal, write)
        }

        fn sync(&mut self) -> Result<()> {
            self.file.sync()
        }
    }

    const PROJECT: Id = Id::from_u128(0x10000000000040008000000000000001);
    const TASK: Id = Id::from_u128(0x20000000000040008000000000000001);
    const MAPPING: Id = Id::from_u128(0x30000000000040008000000000000002);
    const TRANSLATION: Id = Id::from_u128(0x30000000000040008000000000000003);
    const BRANCH_ONE: Id = Id::from_u128(0x50000000000040008000000000000001);
    const BRANCH_TWO: Id = Id::from_u128(0x50000000000040008000000000000002);
    const JOIN: Id = Id::from_u128(0x50000000000040008000000000000003);
    const TIMEZONE: Tz = chrono_tz::Asia::Shanghai;

    struct Fixture {
        _temp: tempfile::TempDir,
        paths: WorkspacePaths,
        queue: Queue,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let fixture = Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tests/fixtures/vault"
            ));
            let root = temp.path().join("vault");
            for relative_path in [
                "projects/rust-os/project.md",
                "projects/rust-os/tasks/memory.md",
                "projects/rust-os/units/read-spec.md",
                "projects/rust-os/units/mapping.md",
                "projects/rust-os/units/translation.md",
            ] {
                let dest = root.join(relative_path);
                fs::create_dir_all(dest.parent().unwrap()).unwrap();
                fs::copy(fixture.join(relative_path), dest).unwrap();
            }
            let paths = WorkspacePaths::from_home(temp.path().to_owned());
            fs::create_dir_all(paths.data_dir()).unwrap();
            fs::set_permissions(paths.data_dir(), fs::Permissions::from_mode(0o700)).unwrap();
            std::os::unix::fs::symlink(&root, paths.vault_root()).unwrap();
            let queue = Queue::open(&root, TIMEZONE, &paths).unwrap();
            Self {
                _temp: temp,
                paths,
                queue,
            }
        }

        fn capture(&self) -> Proposal {
            self.propose(Operation::CaptureTask {
                project_id: PROJECT,
                title: "Test task".to_owned(),
                body: "Literal Markdown\n\n- [ ] Review result\n".to_owned(),
            })
        }

        fn propose(&self, operation: Operation) -> Proposal {
            let id = enqueue(&self.queue.root, TIMEZONE, &self.paths, operation, None).unwrap();
            self.queue.review(id).unwrap()
        }

        fn vault(&self) -> Vault {
            Vault::load(&self.queue.root, TIMEZONE).unwrap()
        }

        fn faulting_core(&self, status: Status) -> ProposalCore<'_, FailBeforePersist<'_>> {
            ProposalCore::new(
                &self.queue.root,
                &self.paths,
                &self.queue.binding,
                TIMEZONE,
                FailBeforePersist {
                    file: self.queue.store(),
                    status,
                },
            )
        }
    }

    fn graph_operation() -> Operation {
        serde_json::from_value(serde_json::json!({
            "kind": "work_unit_graph_diff", "task_id": TASK, "units": [
                {"id": JOIN, "title": "Join", "depends_on": [BRANCH_ONE, BRANCH_TWO]},
                {"id": BRANCH_ONE, "title": "First branch", "depends_on": [MAPPING]},
                {"id": BRANCH_TWO, "title": "Second branch", "body": "Review the map.\n", "estimated_minutes": 25}
            ]
        }))
        .unwrap()
    }

    fn workflow_operation() -> (Operation, String, Vec<u8>) {
        let graph = r#"schema: mcbtodo.workflow/v1
id: reviewed-workflow
name: Reviewed workflow
entry: check
nodes:
  check:
    kind: script
    runner: nushell
    source: scripts/check.nu
    timeout_seconds: 30
    capabilities: []
    outputs: {summary: string}
  report: {kind: action, action: report.create}
edges:
  - {from: check, to: report}
bindings:
  - {from: {node: check, port: summary}, to: {node: report, port: summary}}
"#;
        let source = b"print 'captured source'\n".to_vec();
        let mut sources = mcbtodo_workflow::ScriptSources::new();
        sources.insert("scripts/check.nu".to_owned(), source.clone());
        (
            Operation::PublishWorkflow {
                draft: WorkflowDraft::new(graph.to_owned(), sources).unwrap(),
            },
            graph.to_owned(),
            source,
        )
    }

    #[test]
    fn workflow_proposal_requires_review_and_publishes_the_exact_snapshot() {
        let fixture = Fixture::new();
        let (operation, graph, source) = workflow_operation();
        let proposal = fixture.propose(operation);
        let revision = proposal.workflow_revision().unwrap();
        let store = RevisionStore::new(fixture.paths.state_dir());
        assert!(store.list().unwrap().is_empty());
        assert_eq!(proposal.status, Status::Pending);

        fixture.queue.reject(proposal.id).unwrap();
        assert!(store.list().unwrap().is_empty());
        assert_eq!(
            fixture.queue.review(proposal.id).unwrap().status,
            Status::Rejected
        );
        assert!(fixture.queue.apply(&proposal).is_err());

        let approved = fixture.propose(workflow_operation().0);
        assert!(fixture.queue.apply(&approved).unwrap().is_empty());
        assert!(fixture.queue.apply(&approved).unwrap().is_empty());
        assert_eq!(
            fixture.queue.review(approved.id).unwrap().status,
            Status::Applied
        );
        assert_eq!(store.list().unwrap(), [revision.to_owned()]);
        let published = store.load(revision).unwrap();
        assert_eq!(published.graph_bytes(), graph.as_bytes());
        assert_eq!(
            published.script_sources()["scripts/check.nu"],
            source.as_slice()
        );
    }

    #[test]
    fn applying_workflow_proposal_can_retry_after_publication_before_receipt() {
        let fixture = Fixture::new();
        let proposal = fixture.propose(workflow_operation().0);
        let proposal_id = proposal.id;
        let revision = proposal.workflow_revision().unwrap();
        let error = fixture
            .faulting_core(Status::Applied)
            .apply_reviewed(&proposal)
            .unwrap_err();
        assert!(format!("{error:#}").contains("saving its proposal receipt failed"));
        let store = RevisionStore::new(fixture.paths.state_dir());
        assert_eq!(store.list().unwrap(), [revision]);

        let reopened = Queue::open(&fixture.queue.root, TIMEZONE, &fixture.paths).unwrap();
        let applying = reopened.review(proposal_id).unwrap();
        assert_eq!(applying.status, Status::Applying);
        assert!(
            reopened
                .apply_reviewed(&proposal)
                .unwrap_err()
                .is::<ReviewConflict>()
        );
        assert!(reopened.reject_reviewed(&applying).is_err());
        assert!(reopened.apply_reviewed(&applying).unwrap().is_empty());
        assert!(reopened.apply(&applying).unwrap().is_empty());
        assert_eq!(
            reopened.review(proposal_id).unwrap().status,
            Status::Applied
        );
        assert_eq!(store.list().unwrap(), [revision]);
    }

    #[test]
    fn approved_time_block_updates_the_projection_once_and_rejects_concurrent_edits() {
        let fixture = Fixture::new();
        let operation = || {
            let digest = fixture.vault().revision(MAPPING).unwrap().digest();
            serde_json::from_value(serde_json::json!({
                "kind": "create_time_block",
                "work_unit_id": MAPPING,
                "expected_revision": digest,
                "start": "2026-11-21T09:00:00+08:00",
                "end": "2026-11-21T11:00:00+08:00",
                "availability": "free"
            }))
            .unwrap()
        };
        let approved = fixture.propose(operation());
        let stale = fixture.propose(operation());
        let count = |vault: Vault| vault.work_unit(MAPPING).unwrap().data.time_blocks.len();
        let before = count(fixture.vault());
        assert_eq!(fixture.queue.apply(&approved).unwrap(), [MAPPING]);
        assert_eq!(fixture.queue.apply(&approved).unwrap(), [MAPPING]);
        assert_eq!(count(fixture.vault()), before + 1);
        let error = fixture.queue.apply(&stale).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<WriteError>(),
            Some(WriteError::StaleRevision { id }) if *id == MAPPING
        ));
        let vault = fixture.vault();
        let blocks = &vault.work_unit(MAPPING).unwrap().data.time_blocks;
        assert_eq!(blocks.len(), before + 1);
        assert_eq!(blocks.last().unwrap().availability, Availability::Free);
        let day = "2026-11-21".parse().unwrap();
        assert!(vault.calendar().iter().any(|entry| {
            entry.id == MAPPING
                && entry.kind == mcbtodo_domain::CalendarKind::TimeBlock
                && !entry.busy
                && entry.on_day(day, TIMEZONE)
        }));
    }

    #[test]
    fn approved_inbox_triage_preserves_capture_and_rejects_stale_revision() {
        let fixture = Fixture::new();
        let inbox_id: Id = "90000000-0000-4000-8000-000000000001".parse().unwrap();
        let inbox_dir = fixture.queue.root.join("inbox");
        fs::create_dir_all(&inbox_dir).unwrap();
        let path = inbox_dir.join(format!("{inbox_id}.md"));
        let source = format!(
            "---\nschema: mcbtodo.inbox-entry/v1\nid: {inbox_id}\ncaptured_at: '2026-11-20T12:00:00Z'\ntags: [review]\n---\n\n# Review recovery\n\nKeep this captured body.\n"
        );
        fs::write(&path, &source).unwrap();
        let revision = Vault::load(&fixture.queue.root, TIMEZONE)
            .unwrap()
            .revision(inbox_id)
            .unwrap()
            .digest();
        let operation = || Operation::TriageInbox {
            inbox_id,
            project_id: PROJECT,
            expected_revision: revision.clone(),
        };

        let approved = fixture.propose(operation());
        let stale = fixture.propose(operation());
        assert_eq!(fixture.queue.apply(&approved).unwrap(), [inbox_id]);
        assert_eq!(fixture.queue.apply(&approved).unwrap(), [inbox_id]);
        assert!(fixture.queue.apply(&stale).is_err());

        let updated = fs::read_to_string(path).unwrap();
        assert!(updated.contains(&format!("project_id: {PROJECT}")));
        assert!(updated.contains("# Review recovery"));
        assert!(updated.contains("Keep this captured body."));
        assert!(updated.contains("tags: [review]"));
    }

    #[test]
    fn deadline_proposals_apply_once_and_reject_stale_revisions() {
        let fixture = Fixture::new();
        let operation = |date| {
            let digest = fixture.vault().revision(MAPPING).unwrap().digest();
            serde_json::from_value(serde_json::json!({
                "kind": "set_deadline",
                "target_id": MAPPING,
                "expected_revision": digest,
                "date": date
            }))
            .unwrap()
        };
        let approved = fixture.propose(operation("2026-12-01"));
        let stale = fixture.propose(operation("2026-12-02"));
        assert_eq!(fixture.queue.apply(&approved).unwrap(), [MAPPING]);
        assert_eq!(fixture.queue.apply(&approved).unwrap(), [MAPPING]);
        assert_eq!(
            fixture.vault().deadline(MAPPING),
            Some(Some(Deadline::Date {
                value: "2026-12-01".parse().unwrap()
            }))
        );
        let error = fixture.queue.apply(&stale).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<WriteError>(),
            Some(WriteError::StaleRevision { id }) if *id == MAPPING
        ));
        let clear = fixture.propose(
            serde_json::from_value(serde_json::json!({
                "kind": "clear_deadline",
                "target_id": MAPPING,
                "expected_revision": fixture.vault().revision(MAPPING).unwrap().digest()
            }))
            .unwrap(),
        );
        assert_eq!(fixture.queue.apply(&clear).unwrap(), [MAPPING]);
        assert_eq!(fixture.vault().deadline(MAPPING), Some(None));
    }

    #[test]
    fn reminder_proposals_are_target_checked_atomic_and_revision_bound() {
        let fixture = Fixture::new();
        let project_revision = fixture.vault().revision(PROJECT).unwrap().digest();
        let invalid_target = match submit(
            &fixture.queue.root,
            TIMEZONE,
            &fixture.paths,
            Operation::CreateReminder {
                target_id: PROJECT,
                expected_revision: project_revision,
                schedule: serde_json::from_value(serde_json::json!({
                    "kind": "once",
                    "at": {
                        "value": "2026-11-21T09:00:00+08:00",
                        "timezone": "Asia/Shanghai"
                    }
                }))
                .unwrap(),
                title: "Invalid project reminder".into(),
                body: String::new(),
            },
            None,
        ) {
            Ok(_) => panic!("Project must not be accepted as a reminder target"),
            Err(error) => error,
        };
        assert!(
            invalid_target
                .to_string()
                .contains("existing Task or WorkUnit")
        );

        let make_operation = || {
            let digest = fixture.vault().revision(MAPPING).unwrap().digest();
            serde_json::from_value(serde_json::json!({
                "kind": "create_reminder",
                "target_id": MAPPING,
                "expected_revision": digest,
                "schedule": {
                    "kind": "recurring",
                    "rule": {
                        "start": "2026-11-20",
                        "time": "09:00:00",
                        "timezone": "Asia/Shanghai",
                        "frequency": "weekly",
                        "interval": 2,
                        "dst": {"gap": "skip", "fold": "earlier"}
                    }
                },
                "title": "Review implementation",
                "body": "Check the test results."
            }))
            .unwrap()
        };
        let approved = fixture.propose(make_operation());
        let stale = fixture.propose(make_operation());
        let id = result_id(&approved);
        let before = fixture.vault().reminders().count();
        assert_eq!(fixture.queue.apply(&approved).unwrap(), [id]);
        assert_eq!(fixture.queue.apply(&approved).unwrap(), [id]);
        let vault = fixture.vault();
        assert_eq!(vault.reminders().count(), before + 1);
        let reminder = vault.reminders().find(|doc| doc.data.id == id).unwrap();
        assert_eq!(reminder.data.target_id, Some(MAPPING));
        assert!(reminder.title == "Review implementation");

        let current = fixture.vault();
        VaultStore::new(&fixture.queue.root, TIMEZONE)
            .set_deadline(SetDeadline {
                id: MAPPING,
                deadline: Some(Deadline::Date {
                    value: "2026-12-01".parse().unwrap(),
                }),
                expected_revision: current.revision(MAPPING).unwrap().clone(),
            })
            .unwrap();
        let error = fixture.queue.apply(&stale).unwrap_err();
        assert!(matches!(
            error.downcast_ref::<WriteError>(),
            Some(WriteError::StaleRevision { id }) if *id == MAPPING
        ));
        assert_eq!(fixture.vault().reminders().count(), before + 1);
    }

    #[test]
    fn graph_diff_applies_all_nodes_and_replays_its_receipt() {
        let fixture = Fixture::new();
        let previous = fixture.vault();
        let existing_path = previous.source(MAPPING).unwrap();
        let directory = existing_path.parent().unwrap();
        let ancillary = directory.join("editor-notes.txt");
        fs::write(&ancillary, b"keep these notes").unwrap();
        let existing_bytes = fs::read(existing_path).unwrap();
        #[cfg(unix)]
        fs::set_permissions(directory, fs::Permissions::from_mode(0o750)).unwrap();
        let proposal = fixture.propose(graph_operation());
        let ids = [BRANCH_ONE, BRANCH_TWO, JOIN];
        assert_eq!(fixture.queue.apply(&proposal).unwrap(), ids);
        assert_eq!(fs::read(existing_path).unwrap(), existing_bytes);
        assert_eq!(fs::read(ancillary).unwrap(), b"keep these notes");
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(directory).unwrap().permissions().mode() & 0o777,
            0o750
        );

        let vault = fixture.vault();
        let graph = vault.task_graph();
        let edges: Vec<_> = graph.edges().collect();
        for edge in [
            (MAPPING, BRANCH_ONE),
            (BRANCH_ONE, JOIN),
            (BRANCH_TWO, JOIN),
        ] {
            assert!(edges.contains(&edge));
        }
        assert!(graph.blocked(BRANCH_ONE));
        assert!(!graph.blocked(BRANCH_TWO));
        assert!(graph.blocked(JOIN));
        let unit = vault.work_unit(BRANCH_TWO).unwrap();
        assert_eq!(unit.title, "Second branch");
        assert_eq!(unit.data.estimated_minutes, Some(25));
        assert_eq!(unit.data.parent_task_id, TASK);
        assert_eq!(unit.data.project_id, PROJECT);
        let source = fs::read_to_string(&unit.path).unwrap();
        assert!(source.ends_with("Review the map.\n"));
        fs::write(&unit.path, format!("{source}\nEdited after apply\n")).unwrap();

        let reopened = Queue::open(&fixture.queue.root, TIMEZONE, &fixture.paths).unwrap();
        assert_eq!(
            reopened.review(proposal.id).unwrap().status,
            Status::Applied
        );
        assert_eq!(reopened.apply(&proposal).unwrap(), ids);
        assert!(
            fs::read_to_string(&unit.path)
                .unwrap()
                .ends_with("Edited after apply\n")
        );
    }

    #[test]
    fn graph_diff_uuid_collision_leaves_no_partial_writes_and_can_retry() {
        let fixture = Fixture::new();
        let proposal = fixture.propose(graph_operation());
        let existing = graph_diff::UnitDraft {
            id: JOIN,
            title: "Independent work".to_owned(),
            body: String::new(),
            depends_on: Vec::new(),
            estimated_minutes: None,
        };
        let collision = VaultStore::new(&fixture.queue.root, TIMEZONE)
            .create_work_unit(mcbtodo_vault::CreateWorkUnit {
                unit: existing.work_unit(PROJECT, TASK),
                title: existing.title,
                body: existing.body,
                expected_revision: fixture.vault().revision(TASK).unwrap().clone(),
            })
            .unwrap();
        let original = fs::read(&collision.path).unwrap();

        let error = fixture.queue.apply(&proposal).unwrap_err();
        assert!(
            matches!(error.downcast_ref(), Some(WriteError::DuplicateId { id }) if *id == JOIN),
            "{error:#}"
        );
        let after = fixture.vault();
        assert!(after.source(BRANCH_ONE).is_none());
        assert!(after.source(BRANCH_TWO).is_none());
        assert_eq!(fs::read(&collision.path).unwrap(), original);
        assert_eq!(fixture.queue.review(proposal.id).unwrap(), proposal);

        fs::remove_file(collision.path).unwrap();
        assert_eq!(
            fixture.queue.apply(&proposal).unwrap(),
            [BRANCH_ONE, BRANCH_TWO, JOIN]
        );
    }

    #[test]
    fn graph_diff_rejects_changes_to_reviewed_documents_without_partial_writes() {
        let fixture = Fixture::new();
        let proposal = fixture.propose(graph_operation());
        for id in [TASK, PROJECT, MAPPING] {
            let vault = fixture.vault();
            let path = vault.source(id).unwrap();
            let original = fs::read_to_string(path).unwrap();
            fs::write(path, format!("{original}\nEdited during review.\n")).unwrap();
            let error = fixture.queue.apply(&proposal).unwrap_err();
            assert!(
                matches!(error.downcast_ref(), Some(WriteError::StaleRevision { id: changed }) if *changed == id)
            );
            assert!(
                [BRANCH_ONE, BRANCH_TWO, JOIN]
                    .into_iter()
                    .all(|id| fixture.vault().source(id).is_none())
            );
            assert_eq!(fixture.queue.review(proposal.id).unwrap(), proposal);
            fs::write(path, original).unwrap();
        }
        fixture.queue.reject(proposal.id).unwrap();
        fixture.queue.reject(proposal.id).unwrap();
        assert!(fixture.queue.apply(&proposal).is_err());
    }

    #[test]
    fn migration_checks_pending_and_uncertain_work_without_changing_receipts() -> Result<()> {
        let fixture = Fixture::new();
        let mut proposal = fixture.propose(graph_operation());
        let staged = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(staged.path().to_owned());
        let state = paths.state_dir();
        let mut blockers = Vec::new();
        let vault = fixture.vault();
        assert_eq!(
            audit_work_item_migration(&state, &vault, &mut blockers)?,
            None
        );
        lock_for_snapshot(&fixture.paths)?.copy_to(&paths)?;
        let path = paths.proposals_dir().join(format!("{}.json", proposal.id));
        let bytes = fs::read(&path)?;
        assert_eq!(
            audit_work_item_migration(&state, &vault, &mut blockers)?,
            Some(1)
        );
        assert_eq!(blockers.len(), 1);
        assert!(blockers[0].contains("new review"));
        assert_eq!(fs::read(&path)?, bytes);
        let related = vault.source(MAPPING).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(related)?
            .write_all(b"\nChanged\n")?;
        blockers.clear();
        audit_work_item_migration(&state, &fixture.vault(), &mut blockers)?;
        assert!(blockers.iter().any(|b| b.contains("stale graph reference")));
        for status in [Status::Applying, Status::Rejected, Status::Applied] {
            proposal.status = status;
            let bytes = serde_json::to_vec(&proposal)?;
            fs::write(&path, &bytes)?;
            blockers.clear();
            audit_work_item_migration(&state, &fixture.vault(), &mut blockers)?;
            assert_eq!(blockers.len(), usize::from(status == Status::Applying));
            assert_eq!(fs::read(&path)?, bytes);
        }
        assert_eq!(fs::read_dir(paths.proposals_dir())?.count(), 1);
        Ok(())
    }

    #[test]
    fn snapshot_validation_checks_graph_edges_and_revision_expectations() {
        let fixture = Fixture::new();
        let default_root = fixture.paths.vault_root();
        fs::remove_file(&default_root).unwrap();
        fs::rename(&fixture.queue.root, &default_root).unwrap();
        let queue = Queue::open(&default_root, TIMEZONE, &fixture.paths).unwrap();
        let id = queue.enqueue(graph_operation(), None).unwrap().proposal_id;
        let staged = tempfile::tempdir().unwrap();
        let staged_paths = WorkspacePaths::from_home(staged.path().to_owned());
        let snapshot = lock_for_snapshot(&fixture.paths).unwrap();
        snapshot.copy_to(&staged_paths).unwrap();
        validate_snapshot(&staged_paths).unwrap();
        let path = staged_paths.proposals_dir().join(format!("{id}.json"));
        let original = fs::read(&path).unwrap();
        let mut record: serde_json::Value = serde_json::from_slice(&original).unwrap();
        record["graph"]["diff"]["added_edges"] = serde_json::json!([]);
        fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(
            validate_snapshot(&staged_paths)
                .unwrap_err()
                .to_string()
                .contains("inconsistent edges")
        );
        let mut record: serde_json::Value = serde_json::from_slice(&original).unwrap();
        record["graph"]["expected_revisions"] = serde_json::json!({});
        fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(
            validate_snapshot(&staged_paths)
                .unwrap_err()
                .to_string()
                .contains("inconsistent revision expectations")
        );
    }

    #[test]
    fn task_capture_checks_the_project_revision_and_replay_returns_the_receipt() {
        let fixture = Fixture::new();
        let proposal = fixture.capture();
        let original = fixture.vault();
        let project_path = original.source(PROJECT).unwrap();
        let source = fs::read_to_string(project_path).unwrap();
        assert_eq!(
            serde_json::to_value(&proposal).unwrap()["expected_revision"]
                .as_str()
                .unwrap()
                .len(),
            64
        );
        assert!(
            !fs::read_to_string(fixture.queue.path(proposal.id))
                .unwrap()
                .contains("mcbtodo.project/v1")
        );
        fs::write(project_path, format!("{source}\nExternal edit\n")).unwrap();
        let error = fixture.queue.apply(&proposal).unwrap_err();
        assert!(
            matches!(error.downcast_ref(), Some(WriteError::StaleRevision { id }) if *id == PROJECT)
        );
        let task = result_id(&proposal);
        assert!(fixture.vault().source(task).is_none());
        assert_eq!(
            fixture.queue.review(proposal.id).unwrap().status,
            Status::Pending
        );

        fs::write(project_path, &source).unwrap();
        assert_eq!(fixture.queue.apply(&proposal).unwrap(), [task]);
        let captured = fixture.vault();
        assert_eq!(
            captured
                .outline()
                .iter()
                .filter(|row| row.title == "Test task")
                .count(),
            1
        );
        let path = captured.source(task).unwrap();
        let contents = fs::read_to_string(path).unwrap();
        assert!(contents.ends_with("Literal Markdown\n\n- [ ] Review result\n"));
        fs::write(path, format!("{contents}\nEdited after apply\n")).unwrap();
        assert_eq!(fixture.queue.apply(&proposal).unwrap(), [task]);
        assert!(
            fs::read_to_string(path)
                .unwrap()
                .ends_with("Edited after apply\n")
        );
        assert_eq!(
            fixture.queue.review(proposal.id).unwrap().status,
            Status::Applied
        );
    }

    #[test]
    fn completion_checks_the_work_unit_revision() {
        let fixture = Fixture::new();
        let proposal = fixture.propose(Operation::CompleteWorkUnit {
            work_unit_id: MAPPING,
        });
        let vault = fixture.vault();
        let path = vault.source(MAPPING).unwrap();
        let contents = fs::read_to_string(path).unwrap();
        fs::write(path, format!("{contents}\nUpdated work\n")).unwrap();
        let error = fixture.queue.apply(&proposal).unwrap_err();
        assert!(
            matches!(error.downcast_ref(), Some(WriteError::StaleRevision { id }) if *id == MAPPING)
        );
        assert!(
            fs::read_to_string(path)
                .unwrap()
                .contains("status: in_progress")
        );
    }

    #[test]
    fn blocked_completion_can_retry_when_its_prerequisite_is_done() {
        let fixture = Fixture::new();
        let blocked = fixture.propose(Operation::CompleteWorkUnit {
            work_unit_id: TRANSLATION,
        });
        let error = fixture.queue.apply(&blocked).unwrap_err();
        assert!(
            matches!(error.downcast_ref(), Some(WriteError::Blocked { id }) if *id == TRANSLATION)
        );
        assert_eq!(
            fixture.queue.review(blocked.id).unwrap().status,
            Status::Pending
        );

        let prerequisite = fixture.propose(Operation::CompleteWorkUnit {
            work_unit_id: MAPPING,
        });
        assert_eq!(fixture.queue.apply(&prerequisite).unwrap(), [MAPPING]);
        assert_eq!(fixture.queue.apply(&blocked).unwrap(), [TRANSLATION]);
        assert_eq!(fixture.queue.apply(&blocked).unwrap(), [TRANSLATION]);
        let vault = fixture.vault();
        let source = fs::read_to_string(vault.source(TRANSLATION).unwrap()).unwrap();
        assert!(source.contains("status: completed"));
        let origin = fixture.paths.load_or_create_device_identity().unwrap();
        let events = VaultStore::new(&fixture.queue.root, TIMEZONE)
            .work_unit_completion_export_page(0)
            .unwrap();
        assert_eq!(
            events
                .iter()
                .map(|record| (record.event.work_unit_id, record.origin_device_id))
                .collect::<Vec<_>>(),
            [(MAPPING, Some(origin)), (TRANSLATION, Some(origin))]
        );
    }

    #[test]
    fn failed_applying_intent_leaves_vault_and_queue_untouched() {
        let fixture = Fixture::new();
        let proposal = fixture.capture();
        let path = fixture.queue.path(proposal.id);
        let pending = fs::read(&path).unwrap();
        let error = fixture
            .faulting_core(Status::Applying)
            .apply_reviewed(&proposal)
            .unwrap_err();
        assert!(format!("{error:#}").contains("injected queue publication failure"));
        assert_eq!(fs::read(path).unwrap(), pending);
        assert!(fixture.vault().source(result_id(&proposal)).is_none());
    }

    #[test]
    fn interruption_after_a_vault_write_fences_retries() {
        let fixture = Fixture::new();
        let proposal = fixture.capture();
        let task_id = result_id(&proposal);
        let error = fixture
            .faulting_core(Status::Applied)
            .apply_reviewed(&proposal)
            .unwrap_err();
        assert!(format!("{error:#}").contains("saving its receipt failed"));
        let reopened = Queue::open(&fixture.queue.root, TIMEZONE, &fixture.paths).unwrap();
        let applying = reopened.review(proposal.id).unwrap();
        assert_eq!(applying.status, Status::Applying);
        let path = reopened.path(proposal.id);
        let record = fs::read(&path).unwrap();
        let vault = fixture.vault();
        let task = vault.source(task_id).unwrap();
        let markdown = fs::read(task).unwrap();
        assert!(
            reopened
                .apply(&applying)
                .unwrap_err()
                .to_string()
                .contains("uncertain outcome")
        );
        assert!(reopened.apply_reviewed(&applying).is_err());
        assert!(reopened.reject(proposal.id).is_err());
        assert_eq!(fs::read(path).unwrap(), record);
        assert_eq!(fs::read(task).unwrap(), markdown);
    }

    #[test]
    fn rejecting_is_idempotent_and_prevents_apply() {
        let fixture = Fixture::new();
        let proposal = fixture.capture();
        fixture.queue.reject(proposal.id).unwrap();
        fixture.queue.reject(proposal.id).unwrap();
        assert_eq!(
            fixture.queue.review(proposal.id).unwrap().status,
            Status::Rejected
        );
        assert!(
            fixture
                .queue
                .apply(&proposal)
                .unwrap_err()
                .to_string()
                .contains("rejected")
        );
        assert!(fixture.vault().source(result_id(&proposal)).is_none());
    }

    #[test]
    fn reviewed_decisions_require_the_current_proposal_even_after_a_final_receipt() {
        let fixture = Fixture::new();
        let reviewed = fixture.capture();
        let changed = fixture.queue.edit_record(reviewed.id, |record| {
            record["operation"]["title"] = serde_json::json!("Replacement task");
        });
        let path = fixture.queue.path(reviewed.id);
        let pending = fs::read(&path).unwrap();
        assert!(
            fixture
                .queue
                .apply_reviewed(&reviewed)
                .unwrap_err()
                .is::<ReviewConflict>()
        );
        assert!(
            fixture
                .queue
                .reject_reviewed(&reviewed)
                .unwrap_err()
                .is::<ReviewConflict>()
        );
        assert_eq!(fs::read(&path).unwrap(), pending);
        let task_id = result_id(&changed);
        assert!(fixture.vault().source(task_id).is_none());

        assert_eq!(fixture.queue.apply_reviewed(&changed).unwrap(), [task_id]);
        let applied = fs::read(&path).unwrap();
        assert!(
            fixture
                .queue
                .apply_reviewed(&changed)
                .unwrap_err()
                .is::<ReviewConflict>()
        );
        // Existing clients may replay the receipt, even with the old review.
        assert_eq!(fixture.queue.apply(&reviewed).unwrap(), [task_id]);
        assert_eq!(fs::read(&path).unwrap(), applied);

        let pending = fixture.capture();
        fixture.queue.reject_reviewed(&pending).unwrap();
        let path = fixture.queue.path(pending.id);
        let rejected = fs::read(&path).unwrap();
        assert!(
            fixture
                .queue
                .reject_reviewed(&pending)
                .unwrap_err()
                .is::<ReviewConflict>()
        );
        fixture.queue.reject(pending.id).unwrap();
        assert_eq!(fs::read(&path).unwrap(), rejected);
        assert!(fixture.vault().source(result_id(&pending)).is_none());
    }

    #[test]
    fn competing_reviewed_decisions_share_one_writer() {
        use std::{sync::Barrier, thread};

        let fixture = Fixture::new();
        let proposal = fixture.capture();
        let queue = &fixture.queue;
        let second = Queue::open(&queue.root, TIMEZONE, &fixture.paths).unwrap();
        let start = Barrier::new(2);
        let (approved, rejected) = thread::scope(|scope| {
            let approve = scope.spawn(|| {
                start.wait();
                queue.apply_reviewed(&proposal)
            });
            start.wait();
            let rejected = second.reject_reviewed(&proposal);
            (approve.join().unwrap(), rejected)
        });
        let final_record = queue.review(proposal.id).unwrap();
        let published = fixture.vault().source(result_id(&proposal)).is_some();
        match (approved, rejected) {
            (Ok(ids), Err(error)) => {
                assert_eq!(ids, [result_id(&proposal)]);
                assert!(error.is::<ReviewConflict>());
                assert_eq!(final_record.status, Status::Applied);
                assert!(published);
            }
            (Err(error), Ok(())) => {
                assert!(error.is::<ReviewConflict>());
                assert_eq!(final_record.status, Status::Rejected);
                assert!(!published);
            }
            other => panic!("expected exactly one committed decision, got {other:?}"),
        }
    }

    #[test]
    fn queue_review_is_scoped_and_records_are_private() {
        let fixture = Fixture::new();
        let proposal = fixture.capture();
        let other = Queue::open(&fixture.queue.root, chrono_tz::UTC, &fixture.paths).unwrap();
        assert!(other.list().unwrap().is_empty());
        assert!(other.apply(&proposal).is_err());
        #[cfg(unix)]
        for path in [&fixture.queue.directory, &fixture.queue.path(proposal.id)] {
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn snapshot_copies_only_portable_records_and_keeps_their_bytes() {
        let fixture = Fixture::new();
        let default_root = fixture.paths.vault_root();
        fs::remove_file(&default_root).unwrap();
        fs::rename(&fixture.queue.root, &default_root).unwrap();
        let queue = Queue::open(&default_root, TIMEZONE, &fixture.paths).unwrap();
        let external_root = fixture._temp.path().join("external-vault");
        let project_path = external_root.join("projects/rust-os/project.md");
        fs::create_dir_all(project_path.parent().unwrap()).unwrap();
        fs::copy(
            default_root.join("projects/rust-os/project.md"),
            project_path,
        )
        .unwrap();
        let external_queue = Queue::open(&external_root, TIMEZONE, &fixture.paths).unwrap();
        let external = external_queue
            .enqueue(
                Operation::CaptureTask {
                    project_id: PROJECT,
                    title: "External task".to_owned(),
                    body: String::new(),
                },
                None,
            )
            .unwrap()
            .proposal_id;
        let operation = || Operation::CaptureTask {
            project_id: PROJECT,
            title: "Portable task".to_owned(),
            body: String::new(),
        };
        let portable = queue.enqueue(operation(), None).unwrap().proposal_id;
        let rejected = queue.enqueue(operation(), None).unwrap().proposal_id;
        queue.reject(rejected).unwrap();
        let applied = queue.enqueue(operation(), None).unwrap().proposal_id;
        let applied_result = queue.apply(&queue.review(applied).unwrap()).unwrap();
        fs::write(queue.directory.join(".tmp-staging"), b"partial").unwrap();
        fs::write(queue.directory.join("not-a-uuid.json"), b"ignored").unwrap();
        let noncanonical = format!("{}.json", portable.simple());
        fs::write(queue.directory.join(noncanonical), b"ignored").unwrap();

        let expected = fs::read(queue.path(portable)).unwrap();
        let snapshot = lock_for_snapshot(&fixture.paths).unwrap();
        assert!(matches!(
            OpenOptions::new()
                .write(true)
                .open(queue.directory.join(".lock"))
                .unwrap()
                .try_lock(),
            Err(fs::TryLockError::WouldBlock)
        ));
        let restored = tempfile::tempdir().unwrap();
        let restored_paths = WorkspacePaths::from_home(restored.path().to_owned());
        snapshot.copy_to(&restored_paths).unwrap();
        validate_snapshot(&restored_paths).unwrap();
        let restored_root = restored_paths.vault_root();
        fs::rename(default_root, &restored_root).unwrap();
        let restored_queue = Queue::open(&restored_root, TIMEZONE, &restored_paths).unwrap();
        assert_eq!(fs::read(restored_queue.path(portable)).unwrap(), expected);
        assert_eq!(
            fs::read_dir(&restored_queue.directory)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
                .count(),
            3
        );
        assert!(!restored_queue.path(external).exists());
        assert_eq!(
            restored_queue.review(rejected).unwrap().status,
            Status::Rejected
        );
        let receipt = restored_queue.review(applied).unwrap();
        assert_eq!(receipt.status, Status::Applied);
        assert_eq!(restored_queue.apply(&receipt).unwrap(), applied_result);
        let reviewed = restored_queue.review(portable).unwrap();
        let id = restored_queue.apply(&reviewed).unwrap();
        assert_eq!(restored_queue.apply(&reviewed).unwrap(), id);
    }

    #[test]
    fn snapshot_validator_rejects_external_bindings_and_nonrecord_files() {
        let fixture = Fixture::new();
        let external_root = fixture._temp.path().join("external-vault");
        let project_path = external_root.join("projects/rust-os/project.md");
        fs::create_dir_all(project_path.parent().unwrap()).unwrap();
        fs::copy(
            fixture.queue.root.join("projects/rust-os/project.md"),
            project_path,
        )
        .unwrap();
        let external_queue = Queue::open(&external_root, TIMEZONE, &fixture.paths).unwrap();
        let external = external_queue
            .enqueue(
                Operation::CaptureTask {
                    project_id: PROJECT,
                    title: "External task".to_owned(),
                    body: String::new(),
                },
                None,
            )
            .unwrap()
            .proposal_id;
        fs::remove_file(fixture.queue.directory.join(".lock")).unwrap();
        assert!(
            validate_snapshot(&fixture.paths)
                .unwrap_err()
                .to_string()
                .contains("not bound")
        );
        fs::remove_file(external_queue.path(external)).unwrap();
        fs::write(fixture.queue.directory.join(".stage"), b"incomplete").unwrap();
        assert!(
            validate_snapshot(&fixture.paths)
                .unwrap_err()
                .to_string()
                .contains("invalid proposal snapshot filename")
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_default_vault_is_bound_to_the_default_path() {
        let fixture = Fixture::new();
        let aliased = Queue::open(&fixture.paths.vault_root(), TIMEZONE, &fixture.paths).unwrap();
        assert_eq!(aliased.binding, Binding::Default);
    }
}
