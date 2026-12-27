//! Read-only projection snapshot export for the public v1 contract.
//!
//! The exporter reads the validated Markdown Vault snapshot, projects only the
//! documented entity fields and relations, and publishes an immutable snapshot
//! directory. It never writes business documents or the completion journal.

use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    time::Duration,
};

use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use chrono_tz::Tz;
use mcbtodo_domain::{
    Availability, GraphError, Id, Priority, TaskStatus, TimeBlock, WorkUnitStatus,
    recurrence::ReminderSchedule,
    time::{Deadline, Span},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

pub use crate::coverage::CaptureTimings;
use crate::{Vault, coverage};

/// Contract name written to `manifest.json`.
pub const CONTRACT: &str = "mcbtodo.projection";
/// Contract major version supported by this exporter.
pub const CONTRACT_VERSION: u32 = 1;
/// Manifest file name inside a snapshot directory.
pub const MANIFEST_FILE: &str = "manifest.json";
/// NDJSON record file name inside a snapshot directory.
pub const RECORDS_FILE: &str = "records.ndjson";
/// Explicit Vault identity metadata file at the Vault root.
pub const VAULT_METADATA_FILE: &str = ".mcbtodo-vault.json";
/// Schema identifier of the Vault identity metadata file.
pub const VAULT_METADATA_SCHEMA: &str = "mcbtodo.vault/v1";

const EXPORTER_NAME: &str = "mcbtodo";
pub(super) const STABLE_ATTEMPTS: usize = 3;
pub(super) const STABLE_RETRY_DELAY: Duration = Duration::from_millis(5);
const MAX_METADATA_BYTES: u64 = 4 * 1024;

/// Contract diagnostic codes used by the exporter and snapshot validation.
pub mod codes {
    pub const UNSUPPORTED_CONTRACT_VERSION: &str = "unsupported_contract_version";
    pub const UNSUPPORTED_KIND: &str = "unsupported_kind";
    pub const INVALID_MANIFEST: &str = "invalid_manifest";
    pub const INVALID_RECORD: &str = "invalid_record";
    pub const DUPLICATE_EXTERNAL_ID: &str = "duplicate_external_id";
    pub const DANGLING_REF: &str = "dangling_ref";
    pub const INVALID_REFERENCE: &str = "invalid_reference";
    pub const SNAPSHOT_DIGEST_MISMATCH: &str = "snapshot_digest_mismatch";
    pub const MISSING_VAULT_ID: &str = "missing_vault_id";
    pub const INVALID_VAULT_ID: &str = "invalid_vault_id";
    pub const VAULT_METADATA_WRITE_FAILED: &str = "vault_metadata_write_failed";
    pub const INVALID_VAULT_DOCUMENT: &str = "invalid_vault_document";
    pub const UNSTABLE_VAULT: &str = "unstable_vault";
    pub const VAULT_LOCK_FAILED: &str = "vault_lock_failed";
    pub const INVALID_SNAPSHOT_TARGET: &str = "invalid_snapshot_target";
    pub const SNAPSHOT_PUBLISH_FAILED: &str = "snapshot_publish_failed";
}

/// Error with a stable contract diagnostic code.
#[derive(Debug)]
pub struct ProjectionError {
    code: &'static str,
    message: String,
    source: Option<anyhow::Error>,
}

impl ProjectionError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            source: None,
        }
    }

    /// The contract diagnostic code, such as `missing_vault_id` or `dangling_ref`.
    pub fn code(&self) -> &'static str {
        self.code
    }

    fn io(code: &'static str, action: &str, path: &Path, error: io::Error) -> Self {
        Self {
            code,
            message: format!("{action} {}", path.display()),
            source: Some(error.into()),
        }
    }

    /// Host-only evidence. IPC warnings contain only a safe category.
    pub fn graph(&self) -> Option<&GraphError> {
        self.source.as_ref()?.downcast_ref()
    }
}

impl fmt::Display for ProjectionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ProjectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_ref()
            .map(|e| e.as_ref() as &(dyn std::error::Error + 'static))
    }
}

/// Result of explicitly initializing a Vault identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultIdInit {
    pub vault_id: String,
    /// False when a valid metadata file already existed and was preserved.
    pub created: bool,
}

/// Receipt returned after a snapshot has been published atomically.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportReceipt {
    pub vault_id: String,
    pub snapshot_id: String,
    pub observed_at: String,
    pub record_count: usize,
    pub output: PathBuf,
}

/// One validated Vault observation and the projection bytes derived from it.
///
/// The Vault view and projection bytes are captured from the same verified
/// read: callers that need both business metadata (for example WorkUnit
/// titles) and relation data must not load a second Vault and mix versions.
#[derive(Debug)]
pub struct CapturedProjection {
    pub timings: CaptureTimings,
    /// True when the previous observation was verified byte-for-byte and reused.
    pub reused: bool,
    vault: Vault,
    vault_id: String,
    snapshot_id: String,
    observed_at: String,
    record_count: usize,
    manifest_bytes: Vec<u8>,
    records_bytes: Vec<u8>,
    records_digest: String,
    root: PathBuf,
    rows: RowIndex,
    touched_units: Vec<Id>,
}

impl CapturedProjection {
    /// The exact validated Vault snapshot used to build the projection bytes.
    pub fn vault(&self) -> &Vault {
        &self.vault
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Current WorkUnits added or re-encoded since the previous observation.
    pub fn touched_units(&self) -> &[Id] {
        &self.touched_units
    }

    pub fn vault_id(&self) -> &str {
        &self.vault_id
    }

    pub fn snapshot_id(&self) -> &str {
        &self.snapshot_id
    }

    pub fn observed_at(&self) -> &str {
        &self.observed_at
    }

    pub fn record_count(&self) -> usize {
        self.record_count
    }

    /// Canonical `manifest.json` bytes for this observation.
    pub fn manifest_bytes(&self) -> &[u8] {
        &self.manifest_bytes
    }

    /// Canonical `records.ndjson` bytes for this observation.
    pub fn records_bytes(&self) -> &[u8] {
        &self.records_bytes
    }

    /// SHA-256 of `records.ndjson`, independent of `observed_at`.
    pub fn records_digest(&self) -> &str {
        &self.records_digest
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultMetadata {
    schema: String,
    vault_id: String,
}

#[derive(Debug, Serialize)]
struct Exporter<'a> {
    name: &'a str,
    version: &'a str,
}

#[derive(Debug, Serialize)]
struct SourceEntry {
    path: String,
    sha256: String,
}

#[derive(Debug, Serialize)]
struct Manifest<'a> {
    contract: &'static str,
    contract_version: u32,
    vault_id: &'a str,
    snapshot_id: &'a str,
    observed_at: &'a str,
    exporter: &'a Exporter<'a>,
    sources: &'a [&'a SourceEntry],
}

/// Manifest fields serialized in the same fixed order as `manifest.json`,
/// without the self-referential `snapshot_id` member.
#[derive(Debug, Serialize)]
struct ManifestDigestView<'a> {
    contract: &'static str,
    contract_version: u32,
    vault_id: &'a str,
    observed_at: &'a str,
    exporter: &'a Exporter<'a>,
    sources: &'a [&'a SourceEntry],
}

#[derive(Debug, Serialize)]
struct Record<'a> {
    kind: &'static str,
    id: Id,
    attributes: Attributes<'a>,
    refs: Vec<Ref>,
}

impl Record<'_> {
    fn sort_key(&self) -> (&'static str, Id) {
        (self.kind, self.id)
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Attributes<'a> {
    Project(ProjectAttributes<'a>),
    Task(TaskAttributes<'a>),
    WorkUnit(WorkUnitAttributes<'a>),
    CalendarEvent(CalendarEventAttributes<'a>),
    Reminder(ReminderAttributes),
    InboxEntry(InboxEntryAttributes<'a>),
}

#[derive(Debug, Serialize)]
struct ProjectAttributes<'a> {
    status: &'a mcbtodo_domain::ProjectStatus,
    active_period: Option<Span>,
    deadline: Option<Deadline>,
    tags: &'a [String],
}

#[derive(Debug, Serialize)]
struct TaskAttributes<'a> {
    status: &'a TaskStatus,
    priority: &'a Priority,
    active_period: Option<Span>,
    deadline: Option<Deadline>,
    tags: &'a [String],
}

#[derive(Debug, Serialize)]
struct WorkUnitAttributes<'a> {
    status: &'a WorkUnitStatus,
    priority: &'a Priority,
    estimated_minutes: Option<u32>,
    deadline: Option<Deadline>,
    time_blocks: &'a [TimeBlock],
    workflow_revision: Option<&'a str>,
    tags: &'a [String],
}

#[derive(Debug, Serialize)]
struct CalendarEventAttributes<'a> {
    when: Span,
    availability: Availability,
    tags: &'a [String],
}

#[derive(Debug, Serialize)]
struct ReminderAttributes {
    schedule: ReminderSchedule,
}

#[derive(Debug, Serialize)]
struct InboxEntryAttributes<'a> {
    captured_at: DateTime<Utc>,
    tags: &'a [String],
}

#[derive(Debug, Serialize)]
struct Ref {
    rel: &'static str,
    target_kind: &'static str,
    target_id: Id,
}

const KIND_PROJECT: &str = "mcbtodo.project/v1";
const KIND_TASK: &str = "mcbtodo.task/v1";
const KIND_WORK_UNIT: &str = "mcbtodo.work-unit/v1";
const KIND_CALENDAR_EVENT: &str = "mcbtodo.calendar-event/v1";
const KIND_REMINDER: &str = "mcbtodo.reminder/v1";
const KIND_INBOX_ENTRY: &str = "mcbtodo.inbox-entry/v1";

/// Read the explicitly initialized Vault identity without creating or modifying
/// the metadata file.
pub fn read_vault_id(root: &Path) -> Result<String, ProjectionError> {
    let root = canonical_vault_root(root)?;
    crate::require_markdown(&root).map_err(classify_vault_load_error)?;
    read_vault_id_from(&root)
}

/// Explicitly initialize `.mcbtodo-vault.json` at the Vault root.
///
/// An existing valid metadata file is preserved and returned with
/// `created = false`; malformed or invalid existing metadata is rejected.
pub fn initialize_vault_id(root: &Path) -> Result<VaultIdInit, ProjectionError> {
    let root = canonical_vault_root(root)?;
    let _lock = crate::persistence::lock(&root)
        .map_err(|error| ProjectionError::new(codes::VAULT_LOCK_FAILED, error.to_string()))?;
    crate::persistence::require_settled(&root).map_err(classify_vault_load_error)?;
    if let Some(existing) = read_optional_vault_id(&root)? {
        return Ok(VaultIdInit {
            vault_id: existing,
            created: false,
        });
    }

    let vault_id = Id::new_v4().to_string();
    let metadata = VaultMetadata {
        schema: VAULT_METADATA_SCHEMA.to_owned(),
        vault_id: vault_id.clone(),
    };
    let mut contents = serde_json::to_vec(&metadata)
        .map_err(|error| ProjectionError::new(codes::INVALID_VAULT_ID, error.to_string()))?;
    contents.push(b'\n');

    let path = root.join(VAULT_METADATA_FILE);
    let mut staged = NamedTempFile::new_in(&root).map_err(|error| {
        ProjectionError::io(
            codes::VAULT_METADATA_WRITE_FAILED,
            "staging Vault metadata in",
            &root,
            error,
        )
    })?;
    staged.write_all(&contents).map_err(|error| {
        ProjectionError::io(
            codes::VAULT_METADATA_WRITE_FAILED,
            "writing Vault metadata",
            &path,
            error,
        )
    })?;
    staged.as_file().sync_all().map_err(|error| {
        ProjectionError::io(
            codes::VAULT_METADATA_WRITE_FAILED,
            "syncing Vault metadata",
            &path,
            error,
        )
    })?;
    match staged.persist_noclobber(&path) {
        Ok(_) => {
            sync_directory(&root).map_err(|error| {
                ProjectionError::io(
                    codes::VAULT_METADATA_WRITE_FAILED,
                    "syncing Vault directory",
                    &root,
                    error,
                )
            })?;
            Ok(VaultIdInit {
                vault_id,
                created: true,
            })
        }
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            let existing = read_vault_id_from(&root)?;
            Ok(VaultIdInit {
                vault_id: existing,
                created: false,
            })
        }
        Err(error) => Err(ProjectionError::io(
            codes::VAULT_METADATA_WRITE_FAILED,
            "publishing Vault metadata",
            &path,
            error.error,
        )),
    }
}

/// Capture one verified read-only observation of the six Vault document kinds.
///
/// The returned [`CapturedProjection`] carries both the validated Vault view
/// and the canonical projection bytes derived from that same view. The Vault
/// writer lock is acquired on the existing lock file when present, without
/// creating one. Reads are verified by a second byte-exact scan and retried a
/// bounded number of times when the source changes.
pub fn capture_projection(
    root: &Path,
    timezone: Tz,
) -> Result<CapturedProjection, ProjectionError> {
    capture_projection_at(root, timezone, None)
}

/// Capture one verified observation with an explicit observation time.
pub fn capture_projection_at(
    root: &Path,
    timezone: Tz,
    observed_at: Option<DateTime<Utc>>,
) -> Result<CapturedProjection, ProjectionError> {
    let root = canonical_vault_root(root)?;
    capture_canonical_vault(&root, timezone, observed_at, None)
}

/// Single-owner cache for graph queries. An unchanged observation keeps its
/// original timestamp. Explicit exports always construct a fresh manifest.
#[derive(Default)]
pub struct ProjectionReader {
    last: Option<(PathBuf, CapturedProjection)>,
}

impl ProjectionReader {
    pub fn capture(
        &mut self,
        root: &Path,
        timezone: Tz,
    ) -> Result<&CapturedProjection, ProjectionError> {
        let previous = self.last.take();
        let root = canonical_vault_root(root)?;
        let previous = previous
            .filter(|(path, _)| *path == root)
            .map(|(_, value)| value);
        let next = capture_canonical_vault(&root, timezone, None, previous)?;
        Ok(&self.last.insert((root, next)).1)
    }
}

fn capture_canonical_vault(
    root: &Path,
    timezone: Tz,
    observed_at: Option<DateTime<Utc>>,
    previous: Option<CapturedProjection>,
) -> Result<CapturedProjection, ProjectionError> {
    let mut timings = CaptureTimings::default();
    let lock = acquire_existing_read_lock(root)?;
    let vault_id = read_vault_id_from(root)?;
    let observed_at = observed_at.unwrap_or_else(Utc::now);
    let observed_at = observed_at.to_rfc3339_opts(SecondsFormat::AutoSi, true);
    let input = load_stable_with(STABLE_ATTEMPTS, STABLE_RETRY_DELAY, || {
        coverage::scan(root, &mut timings)
    })?;
    verify_read_lock(root, lock.as_ref())?;
    if input.vault_id.as_deref() != Some(&vault_id)
        || read_optional_vault_id(root)?.as_deref() != Some(&vault_id)
    {
        return Err(ProjectionError::new(
            codes::UNSTABLE_VAULT,
            "Vault identity changed during capture",
        ));
    }
    drop(lock);

    let previous =
        previous.filter(|last| last.vault_id == vault_id && last.vault.timezone == timezone);
    let start = std::time::Instant::now();
    let (previous, mut rows, previous_bytes) = match previous {
        Some(mut last) if input.matches(&last.vault) => {
            timings.reuse_ns = start.elapsed().as_nanos() as u64;
            last.timings = timings;
            last.reused = true;
            last.touched_units.clear();
            return Ok(last);
        }
        Some(last) => (Some(last.vault), last.rows, last.records_bytes),
        None => Default::default(),
    };
    timings.reuse_ns = start.elapsed().as_nanos() as u64;
    let vault = input
        .parse(timezone, previous, &mut timings)
        .map_err(classify_vault_load_error)?;
    let start = std::time::Instant::now();
    let records = build_records(&vault)?;
    validate_records(&records)?;
    let (records_bytes, touched_units) = encode_records(
        root,
        &vault,
        &records,
        &mut rows,
        &previous_bytes,
        &mut timings,
    )?;
    let mut sources: Vec<_> = rows.values().map(|row| &row.source).collect();
    sources.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    let records_digest = format!("sha256:{}", hex::encode(Sha256::digest(&records_bytes)));

    let exporter = Exporter {
        name: EXPORTER_NAME,
        version: env!("CARGO_PKG_VERSION"),
    };
    let digest_view = ManifestDigestView {
        contract: CONTRACT,
        contract_version: CONTRACT_VERSION,
        vault_id: &vault_id,
        observed_at: &observed_at,
        exporter: &exporter,
        sources: &sources,
    };
    let digest_bytes = serde_json::to_vec(&digest_view)
        .map_err(|error| ProjectionError::new(codes::INVALID_MANIFEST, error.to_string()))?;
    let mut hasher = Sha256::new();
    hasher.update(&digest_bytes);
    hasher.update(b"\n");
    hasher.update(&records_bytes);
    let snapshot_id = format!("sha256:{}", hex::encode(hasher.finalize()));

    let manifest = Manifest {
        contract: CONTRACT,
        contract_version: CONTRACT_VERSION,
        vault_id: &vault_id,
        snapshot_id: &snapshot_id,
        observed_at: &observed_at,
        exporter: &exporter,
        sources: &sources,
    };
    let mut manifest_bytes = serde_json::to_vec(&manifest)
        .map_err(|error| ProjectionError::new(codes::INVALID_MANIFEST, error.to_string()))?;
    manifest_bytes.push(b'\n');

    timings.encode_ns = start.elapsed().as_nanos() as u64;
    Ok(CapturedProjection {
        timings,
        reused: false,
        record_count: records.len(),
        root: root.to_owned(),
        touched_units,
        rows,
        vault,
        vault_id,
        snapshot_id,
        observed_at,
        manifest_bytes,
        records_bytes,
        records_digest,
    })
}

/// Export a complete read-only snapshot of the six Vault document kinds.
///
/// The Vault writer lock is acquired on the existing lock file when present,
/// without creating one. Reads are verified by a second byte-exact scan and retried
/// a bounded number of times when the source changes.
pub fn export_projection(
    root: &Path,
    timezone: Tz,
    output: &Path,
    observed_at: Option<DateTime<Utc>>,
) -> Result<ExportReceipt, ProjectionError> {
    let root = canonical_vault_root(root)?;
    validate_output_target(&root, output)?;
    let captured = capture_canonical_vault(&root, timezone, observed_at, None)?;
    publish_snapshot(output, &captured.manifest_bytes, &captured.records_bytes)?;
    Ok(ExportReceipt {
        vault_id: captured.vault_id,
        snapshot_id: captured.snapshot_id,
        observed_at: captured.observed_at,
        record_count: captured.record_count,
        output: output.to_owned(),
    })
}

/// Canonicalize an output path even when its final components do not exist yet.
///
/// Existing components are resolved through symlinks; components below the
/// first missing segment are appended lexically, matching how `create_dir_all`
/// and the publish step will resolve the target.
fn canonicalize_output_path(output: &Path) -> io::Result<PathBuf> {
    let absolute = if output.is_absolute() {
        output.to_path_buf()
    } else {
        std::env::current_dir()?.join(output)
    };
    let mut resolved = PathBuf::new();
    let mut missing = false;
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
                if missing && fs::symlink_metadata(&resolved).is_ok() {
                    resolved = fs::canonicalize(&resolved)?;
                    missing = false;
                }
            }
            Component::Normal(part) => {
                if missing {
                    resolved.push(part);
                } else {
                    let candidate = resolved.join(part);
                    match fs::symlink_metadata(&candidate) {
                        Ok(_) => resolved = fs::canonicalize(&candidate)?,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {
                            missing = true;
                            resolved.push(part);
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
        }
    }
    Ok(resolved)
}

fn validate_output_target(root: &Path, output: &Path) -> Result<(), ProjectionError> {
    let canonical_output = canonicalize_output_path(output).map_err(|error| {
        ProjectionError::io(
            codes::INVALID_SNAPSHOT_TARGET,
            "resolving snapshot output target",
            output,
            error,
        )
    })?;
    if canonical_output == root
        || canonical_output.starts_with(root)
        || root.starts_with(&canonical_output)
    {
        return Err(ProjectionError::new(
            codes::INVALID_SNAPSHOT_TARGET,
            format!(
                "snapshot output target {} overlaps Vault directory {}",
                output.display(),
                root.display()
            ),
        ));
    }
    Ok(())
}

pub(super) fn canonical_vault_root(root: &Path) -> Result<PathBuf, ProjectionError> {
    vault_directory(root).map(|(canonical, _)| canonical)
}

fn vault_directory(root: &Path) -> Result<(PathBuf, fs::Metadata), ProjectionError> {
    let canonical = fs::canonicalize(root).map_err(|error| {
        ProjectionError::io(codes::INVALID_VAULT_DOCUMENT, "opening Vault", root, error)
    })?;
    let metadata = fs::symlink_metadata(&canonical).map_err(|error| {
        ProjectionError::io(
            codes::INVALID_VAULT_DOCUMENT,
            "reading Vault directory",
            &canonical,
            error,
        )
    })?;
    if !metadata.is_dir() {
        return Err(ProjectionError::new(
            codes::INVALID_VAULT_DOCUMENT,
            format!("expected a Vault directory at {}", canonical.display()),
        ));
    }
    Ok((canonical, metadata))
}

/// Borrow a cached result under the same nonblocking publication barrier
/// used by local reads. The caller must still establish that the cached
/// revision is current, e.g. by draining a continuous watcher inside `read`.
/// Only publish the result after this function succeeds. A new Vault may
/// have neither a writer lock file nor an explicit identity.
#[cfg(unix)]
pub fn with_settled_read<T>(root: &Path, read: impl FnOnce() -> T) -> Result<T, ProjectionError> {
    use std::os::unix::fs::MetadataExt;

    let identity = |meta: fs::Metadata| (meta.dev(), meta.ino());
    let (path, directory) = vault_directory(root)?;
    let lock = read_lock(&path, false)?;
    let id = read_optional_vault_id(&path)?;
    let result = read();

    verify_read_lock(&path, lock.as_ref())?;
    if let Some(lock) = &lock {
        let current = fs::symlink_metadata(path.join(".mcbtodo-vault.lock")).ok();
        if !current.is_some_and(|m| {
            m.is_file() && Some(identity(m)) == lock.0.metadata().ok().map(identity)
        }) {
            return Err(ProjectionError::new(
                codes::UNSTABLE_VAULT,
                "Vault lock changed during cached read",
            ));
        }
    }
    crate::persistence::require_settled(&path).map_err(classify_vault_load_error)?;
    if read_optional_vault_id(&path)? != id
        || fs::metadata(root).ok().map(identity) != Some(identity(directory))
    {
        return Err(ProjectionError::new(
            codes::UNSTABLE_VAULT,
            "Vault identity changed during cached read",
        ));
    }
    Ok(result)
}

pub(super) fn read_vault_id_from(root: &Path) -> Result<String, ProjectionError> {
    read_optional_vault_id(root)?.ok_or_else(|| {
        ProjectionError::new(
            codes::MISSING_VAULT_ID,
            format!(
                "Vault identity is not initialized; run `mcbtodo projection init-vault-id` to create {}",
                root.join(VAULT_METADATA_FILE).display()
            ),
        )
    })
}

pub(super) fn read_optional_vault_id(root: &Path) -> Result<Option<String>, ProjectionError> {
    inspect_vault_id(root, &mut None)
}

pub(super) fn inspect_vault_id(
    root: &Path,
    declared_schema: &mut Option<String>,
) -> Result<Option<String>, ProjectionError> {
    let path = root.join(VAULT_METADATA_FILE);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ProjectionError::io(
                codes::INVALID_VAULT_ID,
                "reading Vault metadata",
                &path,
                error,
            ));
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(ProjectionError::new(
            codes::INVALID_VAULT_ID,
            format!(
                "expected a regular Vault metadata file at {}",
                path.display()
            ),
        ));
    }
    if metadata.len() > MAX_METADATA_BYTES {
        return Err(ProjectionError::new(
            codes::INVALID_VAULT_ID,
            format!("Vault metadata file {} is too large", path.display()),
        ));
    }
    let bytes = fs::read(&path).map_err(|error| {
        ProjectionError::io(
            codes::INVALID_VAULT_ID,
            "reading Vault metadata",
            &path,
            error,
        )
    })?;
    let text = String::from_utf8(bytes).map_err(|_| {
        ProjectionError::new(
            codes::INVALID_VAULT_ID,
            format!("Vault metadata file {} is not UTF-8", path.display()),
        )
    })?;
    let metadata: VaultMetadata = serde_json::from_str(&text).map_err(|error| {
        ProjectionError::new(
            codes::INVALID_VAULT_ID,
            format!("invalid Vault metadata file {}: {error}", path.display()),
        )
    })?;
    *declared_schema = Some(metadata.schema.clone());
    if metadata.schema != VAULT_METADATA_SCHEMA {
        return Err(ProjectionError::new(
            codes::INVALID_VAULT_ID,
            format!(
                "unsupported Vault metadata schema {:?} in {}",
                metadata.schema,
                path.display()
            ),
        ));
    }
    canonical_uuid(&metadata.vault_id).ok_or_else(|| {
        ProjectionError::new(
            codes::INVALID_VAULT_ID,
            format!(
                "Vault metadata file {} must contain a canonical lowercase UUID",
                path.display()
            ),
        )
    })?;
    Ok(Some(metadata.vault_id))
}

fn canonical_uuid(value: &str) -> Option<Id> {
    let parsed = Id::parse_str(value).ok()?;
    (parsed.to_string() == value).then_some(parsed)
}

// A concurrent fork may retain the open file description until exec.
// Release at the read boundary even if a duplicate descriptor still exists,
// just as the exclusive WriterLock does.
#[derive(Debug)]
pub(super) struct ReadLock(File);

impl Drop for ReadLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

// A writer may have created the first lock while an unlocked reader was
// scanning. Never wait for it while holding a session mutex.
pub(super) fn verify_read_lock(
    root: &Path,
    lock: Option<&ReadLock>,
) -> Result<(), ProjectionError> {
    crate::require_markdown(root).map_err(classify_vault_load_error)?;
    if lock.is_none() {
        let path = root.join(".mcbtodo-vault.lock");
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            _ => {
                return Err(ProjectionError::new(
                    codes::UNSTABLE_VAULT,
                    "Vault lock appeared during capture",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn acquire_existing_read_lock(root: &Path) -> Result<Option<ReadLock>, ProjectionError> {
    read_lock(root, true)
}

pub(super) fn read_lock(root: &Path, wait: bool) -> Result<Option<ReadLock>, ProjectionError> {
    let lock = existing_lock(root, wait)?;
    crate::persistence::require_settled(root).map_err(classify_vault_load_error)?;
    Ok(lock)
}

fn existing_lock(root: &Path, wait: bool) -> Result<Option<ReadLock>, ProjectionError> {
    let path = root.join(".mcbtodo-vault.lock");
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ProjectionError::io(
                codes::VAULT_LOCK_FAILED,
                "reading Vault lock",
                &path,
                error,
            ));
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(ProjectionError::new(
            codes::VAULT_LOCK_FAILED,
            format!("expected a regular Vault lock file at {}", path.display()),
        ));
    }
    let file = match OpenOptions::new().read(true).open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ProjectionError::io(
                codes::VAULT_LOCK_FAILED,
                "opening Vault lock",
                &path,
                error,
            ));
        }
    };
    if wait {
        file.lock_shared()
    } else {
        file.try_lock_shared().map_err(io::Error::from)
    }
    .map_err(|error| {
        ProjectionError::io(codes::VAULT_LOCK_FAILED, "locking Vault", &path, error)
    })?;
    Ok(Some(ReadLock(file)))
}

pub(super) fn load_stable_with(
    attempts: usize,
    delay: Duration,
    mut scan: impl FnMut() -> Result<coverage::Input>,
) -> Result<coverage::Input, ProjectionError> {
    let attempts = attempts.max(1);
    for attempt in 0..attempts {
        let before = scan().map_err(classify_vault_load_error)?;
        let after = scan().map_err(classify_vault_load_error)?;
        if before == after {
            return Ok(after);
        }
        if attempt + 1 < attempts && !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }
    Err(ProjectionError::new(
        codes::UNSTABLE_VAULT,
        format!(
            "Vault changed while reading; failed to obtain a stable snapshot after {attempts} attempts"
        ),
    ))
}

pub(super) fn classify_vault_load_error(error: anyhow::Error) -> ProjectionError {
    use crate::ReferenceError;
    let code = match (
        error.downcast_ref::<GraphError>(),
        error.downcast_ref::<ReferenceError>(),
    ) {
        (Some(GraphError::DuplicateUnit(_)), _) | (_, Some(ReferenceError::Duplicate(_))) => {
            codes::DUPLICATE_EXTERNAL_ID
        }
        (Some(GraphError::Missing { .. }), _) | (_, Some(ReferenceError::Missing { .. })) => {
            codes::DANGLING_REF
        }
        _ if error
            .downcast_ref::<mcbtodo_domain::WorkItemHierarchyError>()
            .and_then(|e| e.missing_parent())
            .is_some() =>
        {
            codes::DANGLING_REF
        }
        _ => codes::INVALID_VAULT_DOCUMENT,
    };
    ProjectionError {
        code,
        message: "invalid Vault".into(),
        source: Some(error),
    }
}

fn build_records(vault: &Vault) -> Result<Vec<Record<'_>>, ProjectionError> {
    let mut records = Vec::with_capacity(vault.revisions.len());

    for (&id, document) in &vault.projects {
        records.push(Record {
            kind: KIND_PROJECT,
            id,
            attributes: Attributes::Project(ProjectAttributes {
                status: &document.data.status,
                active_period: document.data.active_period,
                deadline: document.data.deadline,
                tags: &document.data.tags,
            }),
            refs: Vec::new(),
        });
    }

    for (&id, document) in &vault.tasks {
        let mut refs = vec![Ref {
            rel: "project",
            target_kind: KIND_PROJECT,
            target_id: document.data.project_id,
        }];
        if let Some(occurrence) = document.data.occurrence {
            refs.push(Ref {
                rel: "template",
                target_kind: KIND_TASK,
                target_id: occurrence.template_id,
            });
        }
        records.push(Record {
            kind: KIND_TASK,
            id,
            attributes: Attributes::Task(TaskAttributes {
                status: &document.data.status,
                priority: &document.data.priority,
                active_period: document.data.active_period,
                deadline: document.data.deadline,
                tags: &document.data.tags,
            }),
            refs,
        });
    }

    for (&id, document) in &vault.units {
        let mut refs = vec![
            Ref {
                rel: "project",
                target_kind: KIND_PROJECT,
                target_id: document.data.project_id,
            },
            Ref {
                rel: "parent_task",
                target_kind: KIND_TASK,
                target_id: document.data.parent_task_id,
            },
        ];
        refs.extend(document.data.depends_on.iter().map(|&dependency| Ref {
            rel: "depends_on",
            target_kind: KIND_WORK_UNIT,
            target_id: dependency,
        }));
        records.push(Record {
            kind: KIND_WORK_UNIT,
            id,
            attributes: Attributes::WorkUnit(WorkUnitAttributes {
                status: &document.data.status,
                priority: &document.data.priority,
                estimated_minutes: document.data.estimated_minutes,
                deadline: document.data.deadline,
                time_blocks: &document.data.time_blocks,
                workflow_revision: document
                    .data
                    .workflow_revision
                    .as_ref()
                    .map(|revision| revision.as_str()),
                tags: &document.data.tags,
            }),
            refs,
        });
    }

    for (&id, document) in &vault.events {
        records.push(Record {
            kind: KIND_CALENDAR_EVENT,
            id,
            attributes: Attributes::CalendarEvent(CalendarEventAttributes {
                when: document.data.when,
                availability: document.data.availability,
                tags: &document.data.tags,
            }),
            refs: Vec::new(),
        });
    }

    for (&id, document) in &vault.reminders {
        let mut refs = Vec::new();
        if let Some(target_id) = document.data.target_id {
            let target_kind = if vault.tasks.contains_key(&target_id) {
                KIND_TASK
            } else if vault.units.contains_key(&target_id) {
                KIND_WORK_UNIT
            } else {
                return Err(ProjectionError::new(
                    codes::DANGLING_REF,
                    format!("reminder {id} references missing Task or WorkUnit {target_id}"),
                ));
            };
            refs.push(Ref {
                rel: "target",
                target_kind,
                target_id,
            });
        }
        records.push(Record {
            kind: KIND_REMINDER,
            id,
            attributes: Attributes::Reminder(ReminderAttributes {
                schedule: document.data.schedule,
            }),
            refs,
        });
    }

    for (&id, document) in &vault.inbox {
        let refs = document
            .data
            .project_id
            .map(|project_id| {
                vec![Ref {
                    rel: "project",
                    target_kind: KIND_PROJECT,
                    target_id: project_id,
                }]
            })
            .unwrap_or_default();
        records.push(Record {
            kind: KIND_INBOX_ENTRY,
            id,
            attributes: Attributes::InboxEntry(InboxEntryAttributes {
                captured_at: document.data.captured_at,
                tags: &document.data.tags,
            }),
            refs,
        });
    }

    records.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
    Ok(records)
}

// The bytes for a row are already in records_bytes. Keep only its range,
// source metadata and a shared reference to the exact Markdown revision.
type RowIndex = BTreeMap<Id, EncodedRow>;

#[derive(Debug)]
struct EncodedRow {
    revision: crate::Revision,
    source: SourceEntry,
    range: std::ops::Range<usize>,
    reminder_target_kind: Option<&'static str>,
}

fn encode_records(
    root: &Path,
    vault: &Vault,
    records: &[Record<'_>],
    rows: &mut RowIndex,
    previous: &[u8],
    timings: &mut CaptureTimings,
) -> Result<(Vec<u8>, Vec<Id>), ProjectionError> {
    let mut touched_units = Vec::new();
    let mut bytes = Vec::with_capacity(previous.len());
    rows.retain(|id, _| vault.revisions.contains_key(id));
    for record in records {
        let id = record.id;
        let start = bytes.len();
        let revision = &vault.revisions[&id];
        let path = vault.source(id).expect("validated document");
        // The reminder's target kind is determined by another document.
        let reminder_target_kind = if record.kind == KIND_REMINDER {
            record.refs.first().map(|r| r.target_kind)
        } else {
            None
        };
        if let Some(row) = rows.get_mut(&id)
            && row.revision == *revision
            && row.reminder_target_kind == reminder_target_kind
            && path
                .strip_prefix(root)
                .is_ok_and(|relative| relative == Path::new(&row.source.path))
        {
            bytes.extend_from_slice(&previous[row.range.clone()]);
            row.range = start..bytes.len();
            continue;
        }
        serde_json::to_writer(&mut bytes, record)
            .map_err(|error| ProjectionError::new(codes::INVALID_RECORD, error.to_string()))?;
        bytes.push(b'\n');
        timings.encoded += 1;
        if record.kind == KIND_WORK_UNIT {
            touched_units.push(id);
        }
        rows.insert(
            id,
            EncodedRow {
                revision: revision.clone(),
                source: SourceEntry {
                    path: relative_source_path(root, path)?,
                    sha256: revision.digest(),
                },
                range: start..bytes.len(),
                reminder_target_kind,
            },
        );
    }
    Ok((bytes, touched_units))
}

fn relative_source_path(root: &Path, path: &Path) -> Result<String, ProjectionError> {
    let relative = path.strip_prefix(root).map_err(|_| {
        ProjectionError::new(
            codes::INVALID_VAULT_DOCUMENT,
            format!(
                "source document {} is outside Vault root {}",
                path.display(),
                root.display()
            ),
        )
    })?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_str().ok_or_else(|| {
                    ProjectionError::new(
                        codes::INVALID_VAULT_DOCUMENT,
                        format!("source path {} is not valid UTF-8", path.display()),
                    )
                })?;
                parts.push(part);
            }
            _ => {
                return Err(ProjectionError::new(
                    codes::INVALID_VAULT_DOCUMENT,
                    format!(
                        "source path {} is not relative and normalized",
                        path.display()
                    ),
                ));
            }
        }
    }
    Ok(parts.join("/"))
}

fn validate_records(records: &[Record<'_>]) -> Result<(), ProjectionError> {
    // IDs are typed UUIDs. Serde writes canonical lowercase hyphenated text.
    let mut kinds_by_id = BTreeMap::new();
    for record in records {
        if let Some(first_kind) = kinds_by_id.insert(record.id, record.kind) {
            return Err(ProjectionError::new(
                codes::DUPLICATE_EXTERNAL_ID,
                format!(
                    "duplicate external ID {} in {} and {}",
                    record.id, first_kind, record.kind
                ),
            ));
        }
    }
    for record in records {
        for reference in &record.refs {
            match kinds_by_id.get(&reference.target_id) {
                None => {
                    return Err(ProjectionError::new(
                        codes::DANGLING_REF,
                        format!(
                            "{} {} ref {} points to missing {} {}",
                            record.kind,
                            record.id,
                            reference.rel,
                            reference.target_kind,
                            reference.target_id
                        ),
                    ));
                }
                Some(actual_kind) if *actual_kind != reference.target_kind => {
                    return Err(ProjectionError::new(
                        codes::INVALID_REFERENCE,
                        format!(
                            "{} {} ref {} expected {} but {} is {}",
                            record.kind,
                            record.id,
                            reference.rel,
                            reference.target_kind,
                            reference.target_id,
                            actual_kind
                        ),
                    ));
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

fn publish_snapshot(output: &Path, manifest: &[u8], records: &[u8]) -> Result<(), ProjectionError> {
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        fs::create_dir_all(parent).map_err(|error| {
            ProjectionError::io(
                codes::INVALID_SNAPSHOT_TARGET,
                "creating snapshot parent directory",
                parent,
                error,
            )
        })?;
    }
    if let Ok(metadata) = fs::symlink_metadata(output)
        && (metadata.file_type().is_symlink() || !metadata.is_dir())
    {
        return Err(ProjectionError::new(
            codes::INVALID_SNAPSHOT_TARGET,
            format!("snapshot target {} must be a directory", output.display()),
        ));
    }

    let staged = tempfile::Builder::new()
        .prefix(".mcbtodo-projection-")
        .tempdir_in(parent)
        .map_err(|error| {
            ProjectionError::io(
                codes::SNAPSHOT_PUBLISH_FAILED,
                "staging projection snapshot in",
                parent,
                error,
            )
        })?;
    write_synced(&staged.path().join(MANIFEST_FILE), manifest)?;
    write_synced(&staged.path().join(RECORDS_FILE), records)?;
    sync_directory(staged.path()).map_err(|error| {
        ProjectionError::io(
            codes::SNAPSHOT_PUBLISH_FAILED,
            "syncing staged snapshot",
            staged.path(),
            error,
        )
    })?;

    if fs::symlink_metadata(output).is_ok() {
        replace_existing_snapshot(staged.path(), output).map_err(|error| {
            ProjectionError::io(
                codes::SNAPSHOT_PUBLISH_FAILED,
                "publishing snapshot at",
                output,
                error,
            )
        })?;
        let _ = fs::remove_dir_all(staged.path());
    } else {
        rename_directory_noclobber(staged.path(), output).map_err(|error| {
            ProjectionError::io(
                codes::SNAPSHOT_PUBLISH_FAILED,
                "publishing snapshot at",
                output,
                error,
            )
        })?;
    }
    sync_directory(parent).map_err(|error| {
        ProjectionError::io(
            codes::SNAPSHOT_PUBLISH_FAILED,
            "syncing snapshot parent directory",
            parent,
            error,
        )
    })?;
    Ok(())
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), ProjectionError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            ProjectionError::io(
                codes::SNAPSHOT_PUBLISH_FAILED,
                "creating snapshot file",
                path,
                error,
            )
        })?;
    file.write_all(bytes).map_err(|error| {
        ProjectionError::io(
            codes::SNAPSHOT_PUBLISH_FAILED,
            "writing snapshot file",
            path,
            error,
        )
    })?;
    file.sync_all().map_err(|error| {
        ProjectionError::io(
            codes::SNAPSHOT_PUBLISH_FAILED,
            "syncing snapshot file",
            path,
            error,
        )
    })
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn replace_existing_snapshot(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::EXCHANGE).map_err(Into::into)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn replace_existing_snapshot(from: &Path, to: &Path) -> io::Result<()> {
    replace_directory_with_backup(from, to)
}

/// Portable replacement for targets without atomic directory exchange.
///
/// Moves the existing directory to a sibling backup, renames the staged
/// snapshot into place, and removes the backup after success. If either rename
/// fails, the previous directory is restored; if restoring itself fails, the
/// previous directory remains at the backup path and the error reports it.
#[cfg(any(
    test,
    not(any(target_os = "linux", target_os = "android", target_vendor = "apple"))
))]
fn replace_directory_with_backup(from: &Path, to: &Path) -> io::Result<()> {
    let backup = unique_backup_path(to)?;
    replace_directory_with_backup_at(from, to, &backup, |source, destination| {
        fs::rename(source, destination)
    })
}

#[cfg(any(
    test,
    not(any(target_os = "linux", target_os = "android", target_vendor = "apple"))
))]
fn unique_backup_path(output: &Path) -> io::Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_BACKUP: AtomicU64 = AtomicU64::new(0);
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    for _ in 0..100 {
        let id = NEXT_BACKUP.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(
            ".mcbtodo-projection-backup-{}-{id}",
            std::process::id()
        ));
        match fs::symlink_metadata(&candidate) {
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(candidate),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a snapshot backup path",
    ))
}

#[cfg(any(
    test,
    not(any(target_os = "linux", target_os = "android", target_vendor = "apple"))
))]
fn replace_directory_with_backup_at(
    from: &Path,
    to: &Path,
    backup: &Path,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    rename(to, backup)?;
    if let Err(replace_error) = rename(from, to) {
        return match rename(backup, to) {
            Ok(()) => Err(replace_error),
            Err(restore_error) => Err(io::Error::new(
                replace_error.kind(),
                format!(
                    "failed to publish new snapshot at {}: {replace_error}; failed to restore previous snapshot from {}: {restore_error}; previous snapshot remains at {}",
                    to.display(),
                    backup.display(),
                    backup.display()
                ),
            )),
        };
    }
    let _ = fs::remove_dir_all(backup);
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn rename_directory_noclobber(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn rename_directory_noclobber(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "snapshot target already exists",
        ));
    }
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::mpsc, thread, time::Duration};

    use mcbtodo_domain::TaskStatus;

    use super::*;

    fn fixture_vault() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("projects/demo");
        fs::create_dir_all(project.join("tasks")).unwrap();
        fs::write(
            project.join("project.md"),
            "---\nschema: mcbtodo.project/v1\nid: 10000000-0000-4000-8000-000000000001\n---\n\n# Demo\n",
        )
        .unwrap();
        fs::write(
            project.join("tasks/task.md"),
            "---\nschema: mcbtodo.task/v1\nid: 20000000-0000-4000-8000-000000000001\nproject_id: 10000000-0000-4000-8000-000000000001\nstatus: todo\n---\n\n# Task\n",
        )
        .unwrap();
        root
    }

    #[test]
    fn portable_snapshot_replacement_swaps_and_cleans_backup() {
        let parent = tempfile::tempdir().unwrap();
        let staged = parent.path().join("staged");
        let snapshot = parent.path().join("snapshot");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("new.txt"), b"new").unwrap();
        fs::create_dir(&snapshot).unwrap();
        fs::write(snapshot.join("old.txt"), b"old").unwrap();

        replace_directory_with_backup(&staged, &snapshot).unwrap();
        assert_eq!(fs::read(snapshot.join("new.txt")).unwrap(), b"new");
        assert!(!snapshot.join("old.txt").exists());
        assert!(!staged.exists());
        let backups: Vec<_> = fs::read_dir(parent.path())
            .unwrap()
            .filter_map(|entry| {
                let path = entry.unwrap().path();
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".mcbtodo-projection-backup-"))
                    .then_some(path)
            })
            .collect();
        assert!(backups.is_empty(), "left backup directories: {backups:?}");
    }

    #[test]
    fn portable_snapshot_replacement_restores_previous_on_rename_failure() {
        let parent = tempfile::tempdir().unwrap();
        let staged = parent.path().join("staged");
        let snapshot = parent.path().join("snapshot");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("new.txt"), b"new").unwrap();
        fs::create_dir(&snapshot).unwrap();
        fs::write(snapshot.join("old.txt"), b"old").unwrap();
        let backup = parent.path().join("backup");

        // Failure moving the staged directory into place restores the old one.
        let mut calls = 0;
        let error =
            replace_directory_with_backup_at(&staged, &snapshot, &backup, |source, destination| {
                calls += 1;
                if calls == 2 {
                    Err(io::Error::other("simulated publish failure"))
                } else {
                    fs::rename(source, destination)
                }
            })
            .unwrap_err();
        assert!(error.to_string().contains("simulated publish failure"));
        assert_eq!(calls, 3);
        assert_eq!(fs::read(snapshot.join("old.txt")).unwrap(), b"old");
        assert!(!snapshot.join("new.txt").exists());
        assert_eq!(fs::read(staged.join("new.txt")).unwrap(), b"new");
        assert!(!backup.exists());

        // Failure moving the old directory to backup leaves the old snapshot.
        let mut calls = 0;
        let error = replace_directory_with_backup_at(&staged, &snapshot, &backup, |_, _| {
            calls += 1;
            Err(io::Error::other("simulated backup failure"))
        })
        .unwrap_err();
        assert!(error.to_string().contains("simulated backup failure"));
        assert_eq!(calls, 1);
        assert_eq!(fs::read(snapshot.join("old.txt")).unwrap(), b"old");
        assert!(!backup.exists());

        // If both publish and restore fail, the previous snapshot stays at backup.
        let mut calls = 0;
        let error =
            replace_directory_with_backup_at(&staged, &snapshot, &backup, |source, destination| {
                calls += 1;
                if calls == 1 {
                    fs::rename(source, destination)
                } else {
                    Err(io::Error::other("simulated rename failure"))
                }
            })
            .unwrap_err();
        assert!(error.to_string().contains("previous snapshot remains at"));
        assert_eq!(calls, 3);
        assert!(backup.join("old.txt").is_file());
        assert!(!snapshot.exists());
        assert_eq!(fs::read(staged.join("new.txt")).unwrap(), b"new");
    }

    #[test]
    fn stable_loader_retries_after_a_change_and_then_succeeds() {
        let root = fixture_vault();
        let task_path = root.path().join("projects/demo/tasks/task.md");
        let mut calls = 0;
        let vault = load_stable_with(
            3,
            Duration::ZERO,
            || {
                calls += 1;
                if calls == 2 {
                    fs::write(
                        &task_path,
                        "---\nschema: mcbtodo.task/v1\nid: 20000000-0000-4000-8000-000000000001\nproject_id: 10000000-0000-4000-8000-000000000001\nstatus: in_progress\n---\n\n# Task\n",
                    )
                    .unwrap();
                }
                coverage::scan(root.path(),&mut CaptureTimings::default())
            },
        )
        .unwrap();
        let vault = vault
            .parse(chrono_tz::UTC, None, &mut CaptureTimings::default())
            .unwrap();
        assert_eq!(calls, 4);
        let task_id: Id = "20000000-0000-4000-8000-000000000001".parse().unwrap();
        let task = vault
            .tasks
            .get(&task_id)
            .expect("stable snapshot contains task");
        assert!(matches!(task.data.status, TaskStatus::InProgress));
    }

    #[test]
    fn stable_loader_fails_when_the_vault_keeps_changing() {
        let root = fixture_vault();
        let task_path = root.path().join("projects/demo/tasks/task.md");
        let mut calls = 0;
        let error = load_stable_with(
            3,
            Duration::ZERO,
            || {
                calls += 1;
                let status = if calls % 2 == 0 { "todo" } else { "in_progress" };
                fs::write(
                    &task_path,
                    format!(
                        "---\nschema: mcbtodo.task/v1\nid: 20000000-0000-4000-8000-000000000001\nproject_id: 10000000-0000-4000-8000-000000000001\nstatus: {status}\n---\n\n# Task\n"
                    ),
                )
                .unwrap();
                coverage::scan(root.path(),&mut CaptureTimings::default())
            },
        )
        .unwrap_err();
        assert_eq!(calls, 6);
        assert_eq!(error.code(), codes::UNSTABLE_VAULT);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reader_release_does_not_wait_for_an_inherited_descriptor() -> Result<()> {
        let root = fixture_vault();
        drop(crate::persistence::try_lock(root.path())?);
        for wait in [false, true] {
            let held = read_lock(root.path(), wait)?.unwrap();
            let inherited = held.0.try_clone()?;
            let blocked = crate::persistence::try_lock(root.path()).unwrap_err();
            assert_eq!(
                blocked.downcast_ref::<io::Error>().map(io::Error::kind),
                Some(io::ErrorKind::WouldBlock)
            );
            drop(held);
            let _writer = crate::persistence::try_lock(root.path())?;
            drop(inherited);
        }
        Ok(())
    }

    #[test]
    fn existing_read_lock_waits_for_an_exclusive_writer_without_creating_a_lock_file() {
        let root = fixture_vault();
        assert!(acquire_existing_read_lock(root.path()).unwrap().is_none());
        assert!(!root.path().join(".mcbtodo-vault.lock").exists());

        let lock_path = root.path().join(".mcbtodo-vault.lock");
        let writer = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&lock_path)
            .unwrap();
        writer.lock().unwrap();
        assert!(verify_read_lock(root.path(), None).is_err());
        let (send, receive) = mpsc::channel();
        let path = root.path().to_path_buf();
        let reader = thread::spawn(move || {
            let lock = acquire_existing_read_lock(&path).unwrap();
            send.send(lock.is_some()).unwrap();
            drop(lock);
        });
        assert!(receive.recv_timeout(Duration::from_millis(100)).is_err());
        drop(writer);
        assert!(receive.recv_timeout(Duration::from_secs(2)).unwrap());
        reader.join().unwrap();
    }

    #[test]
    fn vault_id_is_explicit_idempotent_and_not_derived_from_path() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let initiated = initialize_vault_id(first.path()).unwrap();
        assert!(initiated.created);
        assert!(canonical_uuid(&initiated.vault_id).is_some());
        let repeated = initialize_vault_id(first.path()).unwrap();
        assert!(!repeated.created);
        assert_eq!(repeated.vault_id, initiated.vault_id);
        let other = initialize_vault_id(second.path()).unwrap();
        assert_ne!(other.vault_id, initiated.vault_id);
        assert_eq!(read_vault_id(first.path()).unwrap(), initiated.vault_id);
    }

    #[cfg(unix)]
    #[test]
    fn cached_read_requires_a_settled_vault_and_an_uncontended_lock() -> Result<()> {
        let dir = fixture_vault();
        let root = dir.path();
        let lock = root.join(".mcbtodo-vault.lock");
        let pending = root.join(crate::persistence::PLAN_FILE);
        assert_eq!(with_settled_read(root, || 42)?, 42);
        assert!(!lock.exists());
        let writer = File::create(&lock)?;
        writer.lock()?;
        let busy = with_settled_read(root, || panic!("writer active"));
        assert_eq!(busy.unwrap_err().code(), codes::VAULT_LOCK_FAILED);
        writer.unlock()?;
        with_settled_read(root, || assert!(writer.try_lock().is_err()))?;
        let changed = with_settled_read(root, || fs::write(&pending, "pending").unwrap());
        assert!(changed.is_err());
        assert!(with_settled_read(root, || panic!("pending publication")).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cached_read_rejects_lock_replacement_and_identity_changes() -> Result<()> {
        let dir = fixture_vault();
        let root = dir.path();
        let lock = root.join(".mcbtodo-vault.lock");
        let first = with_settled_read(root, || fs::write(&lock, "").unwrap());
        assert_eq!(first.unwrap_err().code(), codes::UNSTABLE_VAULT);
        let replaced = with_settled_read(root, || {
            fs::remove_file(&lock).unwrap();
            fs::write(&lock, "").unwrap();
        });
        assert_eq!(replaced.unwrap_err().code(), codes::UNSTABLE_VAULT);
        initialize_vault_id(root)?;
        let deleted = with_settled_read(root, || {
            fs::remove_file(root.join(VAULT_METADATA_FILE)).unwrap();
        });
        assert_eq!(deleted.unwrap_err().code(), codes::UNSTABLE_VAULT);
        fs::remove_file(&lock)?;
        let other = fixture_vault();
        let aliases = tempfile::tempdir()?;
        let alias = aliases.path().join("current");
        std::os::unix::fs::symlink(root, &alias)?;
        let moved = with_settled_read(&alias, || {
            fs::remove_file(&alias).unwrap();
            std::os::unix::fs::symlink(other.path(), &alias).unwrap();
        });
        assert_eq!(moved.unwrap_err().code(), codes::UNSTABLE_VAULT);
        Ok(())
    }
}
