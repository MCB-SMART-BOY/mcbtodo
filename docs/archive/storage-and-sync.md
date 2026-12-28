# Storage, recovery and sync model

> **历史资料** · 以下保留归档时的原文及当时的规划。操作前请查阅[现行手册](../storage-and-sync.md)，其他历史资料见[目录](README.md)。

| Data | Authority and lifecycle |
| --- | --- |
| Default or external Markdown Vault | User-editable projects, tasks, WorkUnits, WorkItems, Inbox captures, reminders and calendar documents. CLI, TUI and Daemon writes ultimately use the Vault writer, which checks the observed revision under its write lock. Calendar, Outline and Graph are derived views. |
| `.mcbtodo-events.sqlite3` inside a Vault | Vault-scoped completion facts and recovery intents. Vault owns the publication and recovery decisions. The SQLite adapter implements intent storage and cursor reads. |
| `.mcbtodo-vault.json` inside a Vault | Explicitly initialized Vault identity (`mcbtodo.vault/v1`) used by read-only projection snapshots. Created only by `mcbtodo projection init-vault-id`; export reads it without creating or overwriting it. |
| `~/.mcbtodo/state/focus.sqlite3` | Daemon-owned focus checkpoints and recovery state. The timer uses a separate `FocusSessionStore`. |
| `~/.mcbtodo/state/workflow.sqlite3` | Daemon-owned run queue, attempts, approvals, script grants, schedules, delivery cursors, traces, artifacts and notification outbox. The reminder notification Inbox is stored here, while the capture Inbox lives in Markdown. |
| `~/.mcbtodo/state/workflows/revisions/` and `state/proposals/` under `~/.mcbtodo/` | The revision store holds immutable published workflow snapshots. The private proposal queue holds review state and captured draft bytes. Publication, authorization and execution are separate operations. |
| Device-local files | Sockets, locks, caches and sandbox scratch are recreated as needed. `state/last-view` and `state/device-id` are local to the home. A private Vault backup may contain a SQLite rollback journal needed for recovery. |

Storage entry points are in the [Vault writer](../../crates/vault/src/persistence.rs),
the [SQLite adapter](../../crates/storage-sqlite/src/lib.rs) and the
[Daemon startup](../../apps/mcbtodo-daemon/src/server.rs).

## Complete reads and migration preview

The [Vault inventory](../../crates/vault/src/coverage.rs) feeds local loads,
validation, captured exports, graph queries and staged backup validation.
The local API keeps raw Unix paths. Portable checks also require Markdown
paths representable in the v1 manifest. A root alias resolves to its canonical
directory. Internal symlinks, misplaced business records, unsupported identities
and unknown document schemas fail validation. Root identity remains optional for local
use. The reserved graph staging directory is outside the business layout.

Run `mcbtodo --vault PATH vault coverage --json` before planning a change.
Run `mcbtodo --vault PATH vault work-item migration-preview --json` on a
quiescent copy. The preview maps recurring Task identities, WorkUnits and
committed event targets while preserving the original journal. A generated
preview can still report blockers. Use `migration-rehearsal --json` in its
place to stage, reopen, switch and roll back in a private temporary directory.
A blocked rehearsal exits with status 1. The [migration guide](../vault-markdown.md)
shows how to pair the Vault and offline device state from the same backup.
Inspect unverified stores separately. The rehearsal leaves the production Vault untouched. A local Vault can also contain native WorkItem v2 documents alongside v1 Tasks and WorkUnits.

A [Vault session](../../crates/vault/src/session.rs) records the exact paths and
bytes of successfully synced publications under the writer lock. A completion
also requires the journal commit. An uncertain write, a no-op or a failed
revision check produces no receipt. An active [shared view](vault-views.md)
consumes the already parsed, synced document with its original revision.
Independent reads and standalone writers check the full inventory. A continuous
Linux watcher supplies paths for local reads. In [open mode](vault-capture.md)
the daemon checks directories and known Markdown metadata before writes.
An explicit `--managed-writes` skips these checks between full audits only
under the assumption that this daemon owns every write. Both modes retain
target guards, full startup reads and a 30-second audit schedule. Direct edits may bypass both locks and
notifications. An explicit TUI reload requests an independent observation.
A failed capture leaves the last valid reminder definitions in service.

A [disposable parse cache](../recovery-daily.md) is local to the Daemon. Its
authenticated base and optional overlay live under `~/.mcbtodo/cache/parsed/`.
The private key lives separately at `~/.mcbtodo/state/parse-cache.key`. Omit
both from backup and sync. Entries contain readable titles and typed metadata.
A restart reads the actual Markdown, derives revisions and paths from it,
and checks cross-references and cycles again. Package, parser, identity or
timezone changes invalidate the entries. Standalone writers, exports and
restore validation still use their own full inventory.
Derived views cannot acknowledge events or authorize writes.

### Planning edits and publication

A [Vault plan](../vault-plans.md) binds all edits to one locked inventory and
checks the final dependency graph if edges change. Writers sync candidates
first. For multiple replacements, the durable decision in
`.mcbtodo-plan.pending` precedes any rename. Local readers take an
existing shared lock and refuse a pending decision. If the first lock
appears during capture, readers must take a new observation.
Stop direct edits and run `vault recover-plan` on the original Vault before
backup or upgrade. Recovery validates the complete proposed result and
finishes missing renames. Unrecognized content blocks recovery. Independent
editors can observe an intermediate state. [Batch completion](../done-batch.md) also uses this decision for a single changed
target. It binds the event cursor, the previous event ID and the exact ordered
facts. After syncing the changed directories, a single SQLite transaction
appends those facts. Recovery checks the cursor and any committed suffix
before replacing files. Creation batches and single-target `done UUID`
retain their own publication protocols.

## Transactions and compatibility

The Phase 4 product path stores one `mcbtodo.work-schedule/v1` document at
`work-schedule.md` and independent `mcbtodo.time-block/v1` documents under
`time-blocks/`. Both use the Vault-wide UUID index and source-byte revision
digests. A block optionally holds a WorkItem UUID. Multiple blocks can
reference one WorkItem while preserving its bytes and revision. A cancelled
block retains its identity and source document. Recurrence exceptions are
stored on the series and keyed by the original local date and required fold.

Schedule review binds the exact batch, target revisions, WorkSchedule
revision, canonical Vault path and selected timezone. Confirmation reloads
Markdown under the cooperative Vault writer lock. The same domain engine
rechecks working hours, current Busy occupancy and sibling overlaps before
the batch is staged and rechecks the staged publication against a fresh
read. On filesystems with the required atomic directory operations the
entire batch becomes visible together. On other filesystems publication
fails closed. A failure before publication leaves the live directory intact.
A post-publication sync failure requires reconciliation against the expected
UUIDs and bytes. A directory exchange requires an intact local filesystem
and cooperating writers for the serialized-write guarantee.

The workflow adapter reserves Agent budget, transitions the run to Running,
and inserts the claimed Attempt in one write transaction. A failed claim
rolls back the budget charge before the Daemon can launch a Worker. Result
commit groups steps, artifacts, budget settlement and run progress in a
separate transaction. The completion poller reads facts through
`CompletionEventStore` and submits each page through `CompletionDeliveryStore`.
SQLite rechecks active rules and commits the triggered runs, event receipts
and cursor advances in one transaction. A failed delivery retries from the
durable cursor. If a writer holds the Vault lock, the background reader
backs off for one second and retries from the durable cursor. CLI export
waits for the lock. These transaction guarantees apply to
`workflow.sqlite3`. The Markdown completion path uses a separate journal and
reconciles it against the expected old and new Markdown digests. Its SQLite
implementation belongs to `mcbtodo-storage-sqlite`. Vault keeps the write
lock, Markdown publication, revision comparison and recovery decision. The
completion journal and migration share the Vault writer lock, which explicitly
unlocks when its guard is dropped so an inherited descriptor on Linux cannot
extend the lock's lifetime across a concurrent subprocess launch. The
journal provides durable intent preparation, commit or abort, snapshot
validation and bounded reads. Markdown and the journal recover through the
intent protocol across their separate writes.

Inbox triage also spans separate writes. Vault publishes a Task with a stable
UUID before marking the retained Inbox entry as assigned. A retry after Task
publication checks the exact Task bytes before updating the Inbox entry.
Conflicting edits stop recovery. This applies to foreground, Daemon and
approved proposal writes through the shared Vault path.

New `mcbtodo.work-item/v2` documents are stored at `work-items/<uuid>.md`.
The root may declare `project_id`. A child points to a v1 Task, v1 WorkUnit,
or native WorkItem by `parent_id` and inherits the root's Project. If a child
also declares a Project, it must match that inherited value. The hierarchy
shares the UUID index and source revisions with v1 documents. Outline and
WorkItem queries read that hierarchy, and loading preserves source bytes.
Creation publishes under the canonical root used for the locked snapshot.
Scoped creation checks the observed target revision and can confirm the same
UUID and exact bytes on retry. A conflicting document causes rejection.
The Daemon rejects the request with a conflict if that writer lock is held.
The fixed baseline `a429008` accepts the path during validation and preserves
the bytes through backup and restore, but its Outline skips v2 records. Thus
backup compatibility is not business-read compatibility: use a WorkItem 2.0
binary to list or display these records. No implicit schema upgrade occurs.

WorkItem status serializes as `todo`, `in_progress`, `waiting_review`,
`completed`, `cancelled`, or `archived`. Omission defaults to `todo`.
An active item (`todo`, `in_progress`, or `waiting_review`) can move to
another active state, complete, or cancel. A completed or cancelled item can
reopen to `todo`. An archived item can be read and confirmed by a same-value
write. Every write requires the observed content revision, including a
same-value write. A same-value write retains the source bytes and revision.
A completion or a reopen from `completed` appends a history entry and
changes the revision. A transition without an entry, such as cancelling
and reopening, can restore a prior revision if it restores the exact bytes.

The mixed WorkItem projection maps all six v1 Task statuses to their
identically spelled values and maps all five v1 WorkUnit statuses the same
way (`archived` is a Task and native value). Project rows have no WorkItem
status. Native `depends_on` lists prerequisite UUIDs and defaults to empty.
It can refer to a native WorkItem, a v1 Task, or a v1 WorkUnit in any scope.
Existing v1 WorkUnit edges still point to v1 WorkUnits. Missing, duplicate,
self, and cyclic dependency edges fail validation independently of
containment.

Outline and WorkItem reads derive readiness from the same validated snapshot
as the projected status. Active rows are `ready` when every prerequisite
is completed and `blocked` otherwise, with unsatisfied UUIDs in ascending
order. Terminal rows have `not_applicable` readiness. Cancelled and archived
items leave their dependents blocked. Reopening a prerequisite can
reblock active successors without rewriting them or changing their status.
The legacy WorkUnit Graph and its top-level `blocked` field retain their
original semantics.

Native completion takes the canonical writer lock, reloads the snapshot,
and checks the target revision and prerequisites. The writer compares the
prerequisite bytes again before replacing the target atomically. Direct
and batch status writes append a record when an active item completes or a
completed item reopens. The record and the status become visible in the
same replacement. A same-value write or a rejected change keeps the exact
document and history. Native status updates preserve the body and other
front matter and generate zero WorkUnit completion events.

The leading comment block in `mcbtodo.work-item/v2` front matter can contain
lines beginning with `# mcbtodo completion-history/v1 ` followed by a JSON
object with `kind` (`completed` or `reopened`) and `recorded_at` (UTC timestamp).
Line order establishes publication order for this WorkItem even if the local
clock changes. The timestamp comes from the writer's clock during the locked
operation. `:work-item history` displays the observed time in the Vault's
timezone. Known malformed records in this block fail validation.

The comment representation keeps the strict v2 YAML fields readable by
Phase 2. Tested Phase 2 status and planning edits preserve the comment bytes.
Phase 2 writes and external edits can change status without recording a
transition. Reading or migrating a document never guesses a missing
transition or its time. The history reflects the snapshot restored from
backup because the comments and SHA-256 revision travel with the Markdown.
Restoring an earlier snapshot also restores its earlier history. Tools that
re-serialize YAML or remove comments can discard records.

Native dependency commands add or remove one existing WorkItem UUID at a
time. The target must be native v2. Any of the three WorkItem source
schemas can supply the prerequisite, including in a different Project.
The writer checks the observed target revision and the unified dependency
graph under the Vault lock. Before atomic replacement it rechecks the
target and the affected prerequisite sources. A repeated add is rejected.
Removing an existing item from which the target has no dependency keeps
the bytes and revision. Archived targets accept only that no-op.
An edit to a completed target must leave every remaining prerequisite
satisfied. Dependency commands preserve lifecycle and completion history.

The detailed WorkItem query uses the same source UUID, hierarchy, status and
source-byte revision as Outline. CLI `vault list-work-items --all-schemas` and
`--id` and MCP `list_work_items` and `get_work_item` share this projection.
The CLI list without filters still defaults to native rows. The Outline IPC
keeps its compact row shape.

| Field | v1 Task | v1 WorkUnit | v2 WorkItem |
| --- | --- | --- | --- |
| `estimated_minutes` | — | Optional `u32`, including zero | Optional positive `u32` |
| `planned_time` | — | — | Optional `DateTimeSpan` |
| `active_period` | Optional date or date-time span | — | Optional date or date-time span |
| `deadline` | Optional date or date-time deadline | Optional date or date-time deadline | Optional date or date-time deadline |
| `time_blocks` | — | Ordered blocks with availability | Ordered blocks with availability |
| `depends_on` | — | Ordered v1 WorkUnit UUIDs | Ordered WorkItem UUIDs across schemas |
| `workflow_revision` | — | Optional workflow revision hash | Optional workflow revision hash |
| `evidence` | — | Ordered run/step references | Ordered run/step references |

In `field_capabilities`, `no_corresponding_field` corresponds to the dashes
in the table. `default` marks an unset optional field or empty list, including
an explicitly empty value. The query omits their values and emits `present`
for populated fields. `native_command_write` is `supported` only for v2
`estimated_minutes`, `planned_time` and `depends_on`, subject to the observed revision and
lifecycle checks. The other fields are `unsupported` by native field-edit
commands. Existing v1 commands and manual Markdown edits have their own rules.
Both MCP tools are read-only.

Estimates are independent of calendar reservations. `active_period` and
`deadline` project as non-busy entries. `planned_time` projects to one busy
time block, and each explicit `time_blocks` entry retains its `availability`
(default `busy`). A `DateTimeSpan` has ordered `start` and `end` endpoints
whose RFC 3339 offsets must match its `timezone`. The native set-plan command
uses the effective Vault timezone. Set and clear operations check the
observed revision under the writer lock and recheck bytes before publication.
Same-value edits keep bytes and revision. Archived WorkItems accept only
same-value planning writes.

The Evidence query selects recorded values from the same projection. Its
existing response supplies `evidence: []` and omits `workflow_revision` for
v1 Tasks. A validated hash and UUID/step reference describe the Markdown
record. Publication, authorization and successful-step trace checks belong to
the workflow runtime and v1 completion path. Reads access only the Vault.
Native planning and status edits preserve recorded binding and Evidence and
generate zero v1 completion facts. v1 completion continues to verify its
binding and Evidence and use its existing journal and replay path.

WorkItem batch patches, status changes, recovery, and structural moves bind 1–16
selected UUIDs to their observed query page digest(s), revisions, parent links,
and effective Projects, supporting both single-page and cross-filter selections
without ever silently replacing an observed revision. Preview runs on a read-only Vault snapshot
without acquiring the writer lock or writing files. It validates every target
and computes an approval digest over the canonical Vault root, page digest,
review rows, and guard revisions (targets, completion prerequisites, and—for
moves—the full WorkItem hierarchy and Project set). Confirmation acquires the
existing Vault writer lock (nonblocking on the Daemon path, returning `Conflict`
with zero writes when busy), revalidates every target and guard, and returns
`BatchCommit::Rejected` with zero writes on any revision drift, identity
conflict, tampered approval, or guard change. Once preflight passes, Vault
publishes independent atomic document replacements in display order—rechecking
all guards before each rename—and stops on the first error or unconfirmed
directory sync, reporting per-UUID `published`, `unchanged`,
`published_unconfirmed`, `failed`, or `skipped` outcomes. Every published prefix
leaves the Vault valid for reload and fresh-query retry. Status and recovery
reuse the Phase 1 lifecycle rules (`completed` and `cancelled` reopen to `todo`
while preserving UUID, links, `workflow_revision`, recorded `evidence`, and
Markdown body, with `archived` read-only), and moves modify only the moved
native document while preserving v1 documents and descendant files.
For recorded status changes the preview leaves `next_revision` unset.
Confirmation samples the time under the writer lock and the per-UUID receipt
returns the resulting revision.

### WorkItem migration preview

`vault work-item migration-preview --json` reads a fixed Vault directory and
returns one `mcbtodo.work-item-migration-preview/v1` JSON object. Use a
quiescent Vault snapshot. The command takes no writer lock. It obtains
Markdown, SHA-256 revisions, directory entries and local reference validation
from one Vault load. It reads the Vault completion journal from an isolated
temporary copy outside the Vault. The report includes the timezone used for
validation.

`items` contains the v1 Tasks and WorkUnits in ascending UUID order. Paths
are relative to the Vault and use `/` separators. `proposed.fields` uses
native v2 names and types. `proposed.markdown` contains the exact body
following the closing front matter delimiter, including its title and line
endings. Front matter is a semantic projection. `source.revision` hashes
the original bytes.

| Source or condition | Preview result |
| --- | --- |
| Task and WorkUnit statuses, priority, tags and effective Project | Preserve values. Map WorkUnit `parent_task_id` to `parent_id`. |
| Dates and planning | Preserve Task `active_period`, both kinds of deadline, positive estimates and ordered `time_blocks` with availability and timezone. Legacy scheduling blocks stay in `time_blocks`. A legacy zero estimate is blocked because v2 requires a positive value. |
| Recurrence and occurrences | Block and show the original rule or template/date pair. The native schema has no representation. |
| Unknown front matter | Block and identify keys by JSON Pointer, including nested keys ignored by v1 readers. Front matter that cannot be inspected also blocks the row. |
| Occupied target | Block on an existing UUID-named destination or an ASCII case variant, for portability across filesystems. Report the occupant UUID when its v2 document was loaded. Malformed Markdown or invalid paths fail normal Vault validation. |
| UUID references | Include Project, parent, child, prerequisite, dependent, recurrence, Reminder and deterministically derived Inbox capture links where present. Incoming native WorkItem links retain their UUID targets. Incoming legacy child and dependent links need coordinated review. Linked v1 reminders and retained Inbox captures also require review. |
| Workflow Binding and Evidence | Preserve the hash and every run/step reference in order. Flag a binding for review because the existing completion path still targets v1 WorkUnits. Flag each Evidence reference for workspace verification, including Evidence recorded without a binding. |
| Completion journal | Report committed facts and pending intents in sequence order with event and device identity, the observed and resulting revision, and the delivery flag. Flag affected legacy WorkUnits and parent Tasks. A pending intent blocks all rows pending reconciliation. Preserve journal bytes, sequence, original digests and flags without replaying events. |

`previewable` describes the row against the observed snapshot and its known
references. `blocked` includes fields that v2 cannot represent and links that
still require a legacy schema. These findings describe one row at a time.
The JSON includes `workspace_checks_required` for records stored outside
the Vault. Review published revision bytes and authorizations, run steps and
artifacts, trigger rules, cursors and receipts, proposal target UUIDs and
expected revisions, and focus session and timer references before considering
any conversion. Preview leaves those stores closed. Exit `0` returns the
report, including blockers. Exit `1` reports a failed load or journal read
on stderr before emitting a report.

### Explicit WorkItem migration

Use `vault work-item migration-apply --plan <reviewed.json> --id <uuid>` with
the same Vault and timezone as the preview. Pass each selected UUID as a
separate `--id`. Review the complete JSON produced by the same build and
store it outside the Vault. The command takes the workspace's Daemon state
lock, proposal queue lock and Vault writer lock in that order. Stop the
Daemon and pause other editors and sync writers while migrating or recovering.
The migration CLI uses Unix workspace locking and requires filesystem
support for atomic no-replace rename and directory sync.

Under the locks, apply recomputes the preview and compares the complete
report, including the selected sources' SHA-256 revisions. Destination
occupancy, path case conflicts, unknown fields, recurrence and unmappable
references are errors. Select any v1 children and dependents that would
otherwise lose a required v1 reference in the same batch. Existing native
children and dependencies keep their UUIDs. The ordinary unified loader
validates the entire proposed Vault, including UUID uniqueness, effective
Project, containment and dependency invariants, before publication.

For the default Vault, apply checks pending and applying proposals across
timezones, including their related graph revisions. Affected proposals
must be resolved explicitly. Focus history and timer checkpoints that
still resolve the selected UUID through a v1 WorkUnit block migration.
An active completion rule for a non-completed WorkUnit also blocks migration.
A completed WorkUnit can retain its Workflow Binding and Evidence when the
published revision, successful step and any artifact digest can be verified.
A pending completion intent blocks the batch. The completion journal keeps
its original event and device IDs, sequence, revision hashes and delivery
flags. An event whose resulting revision matches the current selected
source must agree with that WorkUnit's Project, parent and Evidence. Existing
workflow runs, steps, artifact bytes, trigger cursors and receipts are
preserved without replaying events. For an external Vault, proposal checks
use the canonical path in the current workspace. A binding or Evidence
requiring another workspace's history blocks migration.

Apply first syncs a receipt and the exact v1 and prepared v2 Markdown
bytes under `.mcbtodo-work-item-migrations/<transaction UUID>/`. It then
removes each active source before publishing the corresponding v2 document
with a no-replace rename. Archived documents are outside the active loader.
While the receipt is `applying` or `rolling_back`, Vault snapshots, writes
and backup fail with the transaction UUID. Readers crossing a migration
boundary retry against a fresh snapshot. Once committed, an identical
reviewed plan and UUID set returns the existing receipt with
`already_settled: true` and preserves any later v2 edits. A completed
rollback allows applying again after the plan passes the fresh checks.

Run `vault work-item migration-recover --transaction <uuid>` using the
reviewed Vault and timezone to finish the recorded direction. Request
`--rollback` to restore the exact v1 bytes from a committed or interrupted
apply. Recovery checks all live paths against the receipt up front, verifies
archive digests and validates the projected Vault before changing active
documents. Rolling back a committed transaction requires the original v2
bytes and a valid restored reference graph. A conflict is reported without
overwriting the conflicting file. A failure after publication begins
reports the transaction UUID. Recovery retries a partially completed
direction and returns the settled receipt on further invocations. A crash
before receipt publication can leave an inert
`.mcbtodo-work-item-stage-*` directory. Backup captures and validates settled
receipts and excludes those staging directories. Use migration-aware
binaries throughout a recovery and restore a pre-migration backup for
older binaries.

### Private proposal queue

The Client adapter stores version 1 JSON records as `<uuid>.json` in the
private proposal directory. It stages and syncs each file before atomic
publication and syncs the directory before acknowledging a write. All queue
mutations use one exclusive queue lock. Apply and backup acquire it before
the Vault writer lock. Restore validates the queue and copies default-bound
records with their original bytes.

Application checks the binding, timezone, and reviewed record under the
queue lock. Apply checks the captured target and related revisions before
recording intent. Vault then checks the revision tokens under its own writer
lock. Reusing a request ID for the same operation returns its original
submission receipt across status changes. CLI can replay an applied receipt
or repeat a rejection by UUID. TUI decisions carry the record displayed to
the user. MCP submissions queue proposals for human review.

`Applying` is persisted before publication. A write with an uncertain
outcome retains `Applying` and blocks retries and rejection. A workflow
snapshot proposal in `Applying` can resume through a fresh approval because
republication uses the exact reviewed hash. Backup and restore preserve
both forms of `Applying`.

### Workflow runtime stores

`WorkflowHistoryStore` returns typed traversal traces and artifact metadata.
The adapter decodes committed trace JSON in step order. The Daemon still
returns the `trace` and `artifact` fields in the IPC step response. Artifact
reads return at most 8 KiB and a byte offset for resuming an immutable
artifact. Run transitions and step appends compare the stored revision and
detail with the loaded snapshot. A refreshed approval therefore invalidates
an earlier snapshot even when the node and step count are unchanged.

`WorkflowScheduleStore` deactivates rules by UUID in a write transaction.
Disabling prevents future delivery and retains queued runs, completion
receipts, and the latest counters even if delivery advanced after inspection.

`WorkflowProgressStore` serializes host-driven state transitions and step
appends against the active Attempt fence. A host request may move a running
Attempt to same-node Cancelling. Committing a Worker result uses the
Attempt identity and settles Agent budget in the result transaction.
`ScriptAuthorizationStore` persists grants for the exact published revision
and node after host validation.

`NotificationStore` pages workflow and reminder notifications and manages
the reminder delivery outbox. Workflow terminal notifications are written
in the transition transaction. Reminder publication deduplicates on the
reminder UUID and scheduled UTC instant and commits the Inbox entry and
pending delivery together. Restart recovers in-flight deliveries under
exclusive Daemon ownership. The sink may display duplicates if its
acknowledgement is lost on restart. A running Daemon retries a failed
acknowledgement write without sending another notification. Restart
recovery closes exhausted attempts and retains the Inbox entry.

The Daemon startup boundary injects one workflow repository for the
shared transaction scope. Focus persistence uses a separate
`FocusSessionStore`. SQLite atomically recovers interrupted sessions
as `needs_review`. The timer advances its in-memory checkpoint only
after the repository saves it. Daily reports group checkpoints by the
local date of the recorded start time.

Workflow databases migrate from version 1 to 2. Focus uses version 1. Only a
version-zero database with no schema objects can be initialized on open.
Stop the Daemon and make a private backup before changing binaries. Convert
older stores offline with a suitable tool before opening them here.

### Published workflow compatibility

`mcbtodo.workflow-revision/v1` selects compiler semantics v1, covering
graph parsing, compilation and traversal. The revision loader verifies the
SHA-256 of the original snapshot bytes and then checks that the binary
supports those semantics before compiling. Publication and draft proposal
validation use the same compatibility check. Repeat publication keeps the
original hash. Backup and restore use the revision loader during validation
and report incompatible compiler semantics before publishing the destination.

The v1 envelope implicitly binds `report.create` and `task.create` to
their original built-in version 1 contracts. A graph specifying
`action_version` publishes as `mcbtodo.workflow-revision/v2` under compiler
semantics v1. The content hash covers every Action node's manifest,
including ID, version, implementation identity, typed ports, capabilities,
effect, idempotency class, execution class, and artifact media type.
Before admitting execution, the loader checks that the manifest matches the
graph and registered contracts. The built-in implementation identity is a
versioned identifier maintained with the handler. The new `project.exists` and
`text.concat` actions require explicit versions. Their typed outputs are
persisted in step history and their artifact media type is `null`. A v2
publication requires a reader that supports its envelope and every referenced
Action contract. Workflow YAML and IPC retain their schemas.

The Vault write and SQLite step commit have separate durability boundaries.
An interrupted `task.create@1` enters `outcome_unknown`. Explicit
`task.create@2` persists `EffectIntent` and its attempt before creating the
Task. The EffectId is UUIDv5 with the Run UUID as namespace and the name
`mcbtodo.workflow.effect/task.create.v2/{position}/{node}`. The zero-based
history position identifies the logical instance and is stable across
attempts. The same UUID identifies the Task. The intent binds revision, node,
resolved inputs, Vault-relative project path and the original project and
Task document hashes.

The Vault syncs a stage file before the attempt sets the intent to `armed`.
A same-directory atomic no-replace rename consumes the stage and publishes the
Task. Recovery accepts an intact stage and absent destination only when the
original project still matches. It recognizes an already-published Task
through its UUID, original path, exact document bytes and consumed stage.
Missing or conflicting evidence moves the run to `outcome_unknown`. The
receipt, trace, artifact and advancement commit in one SQLite transaction.
On restart a new attempt can reconcile only the still-pending logical effect.
Any previous attempt is fenced out of state updates.

The [historical Vault fixture](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-history/README.md)
records an approval and conditional report run from `a429008`. The regression
compares the ordered trace, waiting and terminal states, artifact, WorkUnit
binding, completion evidence and pending proposal. Other valid v1 snapshots
still load with the v1 compiler. Their original compiler build and prior
execution semantics cannot be inferred from their content hash. Existing
step history is checked during run recovery. Workflows with unrecorded
histories, different branches or external executors lack this fixture's
compatibility evidence.

An incompatible compiler change needs a new semantics version. A binary
that drops v1 support rejects v1 snapshots. Use a binary that supports v1
with a compatible backup to recover that work. Republish a reviewed draft
as a separate revision when opting into different semantics and retain
the earlier run IDs and Evidence references as historical records.

## Saved Views configuration

`~/.config/mcbtodo/saved-views.toml` is per-home client configuration.
It stores named V1 WorkItem queries by stable ID and applies to the Vault
selected for each request. Reading or executing a definition uses the
read-only query path. Creating, updating and removing definitions writes the
user configuration directory only.

On Unix, reading checks the ownership and permissions of the configuration
directories and file, rejects symlinks and additional hard links, and applies
a 1 MiB file limit. For a changed definition the publisher takes the config
writer lock, compares the original bytes, stages and syncs a complete file,
then atomically publishes it. Readers can see either complete file during
publication. An external editor that ignores the lock can still write
between comparison and replacement. See the
[Saved Views contract](../workitem-query.md#saved-views).

## Backup versus multi-device exchange

With the Daemon stopped, `mcbtodo backup` captures the default Vault, its
completion journal, any focus and workflow databases, published revisions,
default-bound proposals, `config.toml` and `agents.toml` if present.
`codex.toml`, `keymap.toml` and `saved-views.toml` are outside that inventory.
Restore validates a private staged copy before publishing it into a fresh home.
The CLI owns workspace
locks, file permissions, inventory checks and publication. See the
[backup and restore implementation](../../apps/mcbtodo/src/backup.rs).

The selected Vault is the default when its canonical path exactly matches
the configured default root. A symlink alias to that root keeps default
proposal binding. Backup copies the real directory and verifies its device
and inode against the opened directory. Restore produces ordinary directory
contents. Backup excludes external Vaults and rejects symlinks inside the
default Vault. The case is covered by the
[backup regressions](../../apps/mcbtodo/src/backup_tests.rs).

`mcbtodo-storage-sqlite` copies the focus and
workflow stores with committed WAL data into standalone snapshots. Its
read-only validator checks the SQLite header before opening the file, verifies
structural integrity and declared foreign keys, checks for the expected store
table, and checks compatibility with the version accepted at Daemon startup.
Capture and restore reject a workflow snapshot if a step references a missing
artifact, even when SQLite reports that the file is structurally intact.
Workflow schema version 2 adds the effect ledger. Validation checks intent
identity and run binding, and checks committed receipts against their attempt,
step and artifact. A stopped-workspace backup copies the Vault stage or
published Task alongside the workflow snapshot. Pending effects are checked
against those Vault files when the restored Daemon resumes. Historical
receipts remain as recorded even if the user later edits the published Task.
Focus snapshots require version 1
and validate every session with the checkpoint decoder used at startup. This
catches malformed historical values that could break reports. A running
checkpoint stays intact in the snapshot and is marked for review when the
restored Daemon starts. Workflow snapshots also require version 1 or 2. On opening a version 1 database, the Daemon upgrades it to version 2.
Validation preserves the snapshot bytes. A WAL-mode
snapshot is rejected before SQLite can create sidecars in the staging directory.
Vault staging validates Markdown once and uses that snapshot to check the
before or after digest of any pending completion. SQLite rollback recovery
runs on a disposable copy.

The [completion journal](../../crates/storage-sqlite/src/completion_journal.rs)
uses TRUNCATE rollback journaling per connection with EXTRA synchronization.
A successful transaction can leave a zero-length
`.mcbtodo-events.sqlite3-journal` beside the database. Keep any rollback
file with the database during backup. Recovery can require a nonempty file.
Do not discard it or switch this database to WAL. The intent and committed
fact still bracket the Markdown replacement. See the [completion
measurements](../complete-pipelines.md) for disk and in-memory runs.

Available evidence and install scope are in the [architecture assessment](architecture-assessment.md).

`mcbtodo vault completion-events --after 0` exports a page of up to 64
committed records as JSON Lines. Each line contains `sequence`, `event`, and
`observed_revision`, the journaled SHA-256 of the exact pre-completion WorkUnit
Markdown bytes. Existing journal entries already contain this digest.
Pass the last processed sequence to `--after` to resume from an exclusive
cursor in the same journal. An empty page means the journal has no newer
committed records at read time. Use the event's original `event_id` to
recognize a repeated export. Running without `--after` keeps the original
whole-journal format with one bare event per line.

Pages also include `origin_device_id` when the original writer supplied an
installation identity. The CLI and reviewed completion proposals share a
random UUID created on demand in `~/.mcbtodo/state/device-id`. An explicit
external Vault uses the same identity as the default Vault for that home.
The journal saves the identity in the same row as the pending completion.
Recovery and export reuse the recorded value. A read-only export leaves the
installation identity file untouched.

An ordinary writable open upgrades verified version 1 or 2 completion journals to version 3 in a transaction. Recovery of a durable decision requires version 3. Unknown layouts and incomplete legacy schema records are rejected. Stop all writers and preserve an offline copy before upgrading. Verify event identities and counts on the copy first.

Backup preserves event origins in the journal and excludes `device-id`.
Restoring to a fresh home generates a different identity on the first
completion there. Manually cloning the file copies the identity. It is a
home-scoped provenance label, and device authentication requires a
separate mechanism.

`mcbtodo vault completion-events --after 0 --logical` uses the same bounded
page and returns `sequence` and `envelope` on each line. The envelope has
schema `mcbtodo.completion-event/v1` and event type `work_unit.completed`.
`event_id` and `idempotency_key` both carry the original event UUID.
`entity_id` identifies the WorkUnit and `created_at` records the original
completion time. `observed_revision` carries the pre-completion digest.
`payload` contains `project_id`, `parent_task_id`, `previous_status`, and
`evidence`. Historical records with unknown origin omit `origin_device_id`.
The application projects the envelope from the journal record after reading
it. All three output formats use the existing journal schema.

## Manual completion import

`mcbtodo vault import-completion-events` reads logical JSON Lines from
standard input. Use an event file from a trusted source and a destination
Vault that still has the exact pre-completion WorkUnit Markdown. The
import checks the digest, task and project identity, previous status,
prerequisites and evidence already present in the destination. Evidence
references point into local workflow history, so this import only accepts
events that preserve the destination's existing references.

The Vault records the original event UUID, time and origin, including
unknown origins. It assigns a sequence from the receiving journal.
Reimporting an identical event succeeds without a second update. Reusing
a UUID with altered content fails. A different Markdown revision also
fails and leaves the document unchanged. Input is processed in file order
and committed one record at a time. On failure, correct the reported line
and retry the file. The existing completion intent protocol resolves
interrupted publication against the pre- and post-completion digests. The
Daemon triggers workflows only for local completion actions. Imported facts
still appear in exports and backups.

## Read-only projection snapshots

`mcbtodo projection export` writes the versioned snapshot contract described in
[the projection contract](../contracts/mcbtodo-projection-v1.md). It reads the six
Vault document kinds through the existing `Vault` validation, acquires a shared
lock on an already existing `.mcbtodo-vault.lock` when present, and verifies a
stable source set by reloading and comparing document paths and exact source
byte digests with bounded retries. It never creates the lock file, writes
business Markdown, opens the completion journal, or emits SQLite execution
state. The snapshot is staged as `manifest.json` plus `records.ndjson` in the
output parent directory and published by no-replace rename or atomic directory
exchange, so a failed export leaves an existing snapshot intact. Vault
identity lives in `.mcbtodo-vault.json` and is initialized explicitly; the
exporter never creates it or derives it from the Vault path.

The available exchange is manual and limited to WorkUnit completion facts.
Device authentication, transport and merging divergent edits remain planned.
Timestamps record observation time. The sequence belongs to one journal,
and an origin UUID is provenance supplied by the input. Use database files
for private backup and restore, and use the logical envelope for event
exchange. Import eligibility and local trigger filtering are implemented in
the [Vault writer](../../crates/vault/src/persistence.rs) and
[completion journal](../../crates/storage-sqlite/src/completion_journal.rs).

## Offline logical WorkItem exchange

`mcbtodo sync export --id UUID ...` writes an `mcbtodo.logical-sync/v1`
JSON package to stdout. The command requires explicit selection of 1–128 native
`mcbtodo.work-item/v2` records. Also select every native parent and dependency
reachable from those records. Project references are the distinct Project
UUIDs declared in the selected Markdown. A recipient must supply matching
Projects locally, and its Project titles, contents and filenames may differ.
The package has an 8 MiB limit, including JSON encoding.

Both arrays are sorted by UUID and contain unique entries. Each WorkItem row
contains `id`, `base_revision`, `revision`, and `markdown`. The lowercase
SHA-256 `revision` covers the exact UTF-8 Markdown bytes, including comments
and the body. With `--base PACKAGE`, the prior package's `revision` becomes
the expected destination `base_revision` for each matching UUID. Unmatched
rows use `null`, which authorizes creation only. The sender and recipient
must choose a known common base. No timestamp, device metadata, filesystem
path, or machine-local cursor participates in export.

The allowlist covers WorkItem Markdown and Project UUIDs. Standalone Projects,
legacy Tasks/WorkUnits, references to legacy WorkItems, WorkItems with Workflow
Bindings or Evidence, deletions and all other object families are outside v1.
Credentials, installation configuration, runtime SQLite and sidecars, and
rebuildable indexes are outside the package inventory. Review the included
Markdown for any sensitive text before transferring it. Transport is a
user-managed local file. Package digests check content and confirmation
scope. Trusted provenance is the sender/recipient's responsibility.

`sync preview PACKAGE` reads the selected Vault and prints a JSON report of
Project revisions and WorkItem dispositions. An absent UUID with a null
base is a `create`, an exact base match is an `update`, and an exact desired
revision is `unchanged`. A stale revision, UUID of another type, unsupported
local record or occupied destination blocks the batch. The projected entire
Vault goes through its normal domain validation, including inherited Project
scope and graph invariants. Missing references, unsupported versions, malformed
records, and invalid projected state block publication. A blocked preview
returns exit 1. When a package can be decoded, the report includes the blockers
and a null `confirmation`. Decode errors appear on stderr.

`sync apply PACKAGE --confirm DIGEST` checks the reviewed package, destination
Vault path, timezone, and referenced Project revisions. It reviews the
destination again under the existing canonical Vault writer lock. The
confirmation allows a WorkItem to be either at its approved base or its
desired revision, so repeating a successful import is a no-op. An independent
edit with a different revision requires a fresh review and an agreed base.
New paths are derived from UUIDs. Updates use the existing local WorkItem's
path. Apply has no Markdown lifecycle side effects, including workflow
execution or completion-event delivery.

Publication stages one flat WorkItem directory, stages and syncs the changed
files, retains unchanged files, checks the Vault again, then atomically
exchanges the directory or uses no-replace rename for the first import.
The Vault loader checks the directory generation around a read. It asks readers
to retry when publication overlaps their snapshot. Backup and restore use the
active directory, with `.mcbtodo-logical-sync-*` directories at the Vault root
reserved for inactive staging and displaced files.

After interruption before publication the active directory has the old
bytes. After exchange but before root-directory sync, a live process can
observe the new bytes and the command can fail with publication unconfirmed.
Reload the Vault and retry the same package and confirmation. An already
published retry syncs the root and reports zero writes. Keep a private backup
for recovery from storage failure and pause non-cooperating filesystem writers
while applying. The Linux tests check process interruption and restart. See
the recorded platform and failure-window coverage in the
[Phase 8 acceptance](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase8-logical-sync/report.md).
