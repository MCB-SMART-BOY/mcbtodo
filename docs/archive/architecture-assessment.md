# Architecture Acceptance Assessment

> **历史资料** · 以下保留归档时的原文及当时的规划。操作前请查阅[现行手册](../architecture-assessment.md)，其他历史资料见[目录](README.md)。

Assessment baseline: 2026-11-23. This records what the local implementation
can demonstrate, not what the product design intends to provide. The dated
evidence is a snapshot and must be refreshed when acceptance checks change;
documentation ownership and synchronization rules are in
[`docs/README.md`](../README.md).

## Planning one day together (2026-12-18)

The Linux ARM64 [workbench](../day-plans.md) reads pending work, ready work and
calendar occurrences at one Vault revision. A schedule proposal may include
deadline, title and dependency edits on existing work. CLI, TUI, GUI and
MCP share one local plan. Approval and batch undo are human client actions.

- `scripts/mcp-plan.mjs` ran over stdio and through a local Codex app-server
  without invoking a model. Two competing revisions yielded one winner.
  Two of three rows were adopted. Restart preserved the draft and the
  reverse operation restored both files. An external edit prevented a stale
  approval and a stale undo. CLI and MCP agreed on 160 extra work items.
- `crates/tui/smoke-daily.sh --workbench` used tmux down to 24 by 5.
  `gui/smoke-x11.sh --plan` used an Xvfb window down to 480 by 570.
  Each received an MCP draft, resolved an overlap, skipped a deadline and
  reviewed a batch before applying it. The desktop demo also received a
  draft through Codex. Calendar counts changed from three to five and
  back to three after approval and undo.
- `scripts/smoke-plan-recovery.sh` stopped a real daemon after its first
  replacement on both apply and undo. Restart reconstructed missing
  stages. A divergent file prevented further recovery writes. Restoring
  the expected test file allowed recovery to finish, byte for byte.
  Vault tests cover five interruption points, a missing private decision,
  a subset that would introduce a cycle and a new overlapping commitment.
- The packaged smoke verifies a three-row draft, two selected changes and
  undo. The full board returns all visible items. Large boards still pay
  to sort and encode results. Archive retention, a week of real usage,
  cross-machine authority and concurrent external editor isolation remain
  outside this evidence.

## Resuming work and delegating daily actions (2026-12-18)

On Linux ARM64 the [next-day flow](../resume.md) ran against a private default
Vault. The application indexes one review day, rebuilding on a date change
and updating affected work on document changes. The Vault checks revisions
and candidate dependency graphs. Clients choose focus, input and confirmation.
The [stdio adapter](../mcp-daily.md) uses the same daily service. Direct edits
require explicit delegation when starting the server.

- `scripts/smoke-midnight.sh` advanced isolated processes from 23:58 to
  00:03 in Asia/Shanghai. The following-day view rolled over, a pinned
  terminal stayed fixed, and undo restored an interval after daemon restart.
- `crates/tui/smoke-daily.sh --resume` and `gui/smoke-x11.sh --resume`
  exercised real terminal and desktop input, stale edits and dependencies.
  GUI evidence covers Xvfb, including the narrow layout.
- `scripts/mcp-daily.mjs` checked stale revisions, preview proofs, restart
  and direct write rejection by default. Codex app-server discovered the
  tools, read the review and created work through a separately authorized
  connection. This test used no language model.

Single-work undo retains a private local document copy, leaves completion
events intact and cannot recall external effects. History for batch edits
and multi-user authorization remain outside this check.

## Editing from an empty workspace (2026-12-18)

The [daily loop](../daily-loop.md) covers first capture, filing, creation,
dependency, deadline, scheduling, moving, completion and follow-through.
Linux ARM64 runs used a private Daemon with real CLI processes, a terminal
multiplexer and GPUI under Xvfb. In each interactive client an intervening
CLI edit prevented a stale replacement. The packaged workspace smoke test
also checks a daemon restart. A personal conflict warning is advisory.
There is no distributed reservation or multi-user authority in this path.

## Batch writes and the daily workspace (2026-12-18)

The [blueprint review](../blueprint-review.md) separates functional gaps from
performance work. [Batch completion](../done-batch.md) uses one ordered
submission and a durable decision. Local tests cover exit before publication,
partial renames, missing stages, conflicting files, stale event cursors,
transaction rollback and replay after SQLite commit. A 1,024-item batch
crossed 16 event pages. Four workflow schedules fired once each across a
restart. This is local process recovery on Linux ARM64.

The [terminal](../tui-daily.md) and [desktop preview](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/docs/gui-daily.md) share
version-checked direct neighbors. Real terminal and Xvfb checks observed
automatic refresh after a CLI batch. Single-block rescheduling is covered
above. Native desktop acceptance, a workflow canvas and distributed
ownership remain open.

## Completion and batch reads (2026-12-18)

The [completion study](../complete-pipelines.md) covers a single write barrier,
direct unlocks, sparse blocked-state patches, and versioned batch reads.
The [application probe](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/crates/application/tests/runtime_workload/completion_stages.rs)
checks the completion journal and contrasts the final predecessor with the
join itself. The [CLI probe](../../apps/mcbtodo-daemon/examples/complete_pipelines.rs)
compares serial processes and actual pipes, with separate view and codec
measurements. Local Btrfs runs split journal preparation, prerequisite
checks, Markdown replacement and journal finalization. Synthetic widths
reach 2,048 on Linux ARM64. No real-world
edit distribution or distributed transaction protocol has been evaluated.

## Parse recovery and daily queries (2026-12-18)

The [recovery and query measurements](../recovery-daily.md) cover the disposable
base and overlay, six source types, format invalidation and daemon restarts.
The [release probe](../../apps/mcbtodo-daemon/examples/daily_queries.rs)
compares four CLI reads with socket pages and a live TUI baseline. The
measurements use synthetic local Vaults. A restart still reads all Markdown
and validates the graph. Stable short numbers and creation remain open.

## Local change capture (2026-12-18)

The [capture experiments](vault-capture.md) extend the daemon baseline below.
Default local writes check known Markdown files and directory inventories.
The optional single-writer mode relies on notifications between full audits.
It does not enforce exclusive access. The [failure tests](../../crates/vault/src/session/experiments.rs)
compare both modes with a fresh Vault. A [test-only record](../../crates/vault/src/session/record.rs)
identifies interrupted publications but cannot establish complete external
coverage after restart. Both modes still check the actual files on startup.
See the [CLI decisions](../cli-review.md) for current and planned commands.

## Daemon submission and observation (2026-12-18)

The [daemon workload](daemon-submission.md) supersedes the earlier
single-connection checkpoint. A bounded set of local readers shares
same-scope results. [Admission tests](../../apps/mcbtodo-daemon/src/server/ipc/tests.rs)
exercise a paused owner, timer progress, a queued write, external changes,
replay and lock failure. [Session tests](../../crates/vault/tests/session.rs)
exercise path evidence, restored mtimes, missed hints, hard links and recovery.
A write still checks the metadata of known Markdown files on the local fast
path. Periodic audits, startup and manual reload retain independent reads.
Published commands can succeed even if their projection fails. The
measurements use synthetic Vaults on local filesystems. Remote ownership,
durable deduplication and cross-machine failover remain open.

## Meros facade and execution (2026-12-18)

The [current integration and measurements](meros-runtime.md) supersede the
registry pin and application-owned message loop in earlier assessments.
The adapter uses the Meros 0.3 facade from crates.io. Both graph paths use a Meros
Runtime partition. The application can submit a plan and share a receipt.
The [concurrency tests](../../crates/application/tests/concurrent_views.rs)
check stale revisions, FIFO delivery, sharing across five threads and isolation.
[Publication tests](../../crates/vault/src/persistence/plan/publication/tests.rs)
keep an earlier observation alive across a later commit. Standalone
registry packaging requires a facade release with the runtime feature.

## Planning batches and structural projections (2026-12-18)

The [measurements and operational guide](../vault-plans.md) cover Linux AArch64
release binaries, two fixture Vaults and synthetic dependency graphs.
[CLI tests](../../apps/mcbtodo/tests/plan.rs) and
[interruption tests](../../crates/vault/src/persistence/plan/publication/tests.rs)
exercise stale edits, cyclic intermediate states, conflict preservation,
repeated recovery and process exit. The [concurrency tests](../../crates/application/tests/concurrent_views.rs)
cover independent owners and readers racing publication. The daemon and
client exercise versioned structural patches over local IPC. These tests
do not simulate power loss, partitions or remote failover.
## Phase 4 scheduling product slice (2026-11-30)

The local CLI persists and queries working hours and standalone time blocks.
The archived New York replay verifies independent UUIDs after process reopen,
recurrence exceptions, offset and midnight behavior, legacy Calendar and
Focus compatibility, and all-or-nothing rejection after Busy or revision
changes. The product and Runtime joint candidate still owns scheduling
proposal durability, TUI/IPC/MCP parity, and the complete Case 2 and Case 3
journeys. See the [fixed-SHA evidence and handoff](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase4-scheduling-product/report.md).

## Phase 8 offline WorkItem exchange (2026-11-30)

The Linux AArch64 acceptance used two synthetic Vaults and real CLI subprocesses
for bidirectional exchange, byte-exact export, conflict rejection, and readback.
The Vault fault harness exercised all-or-none visibility and retry before and
after directory exchange. Backup and restore retained the active directory.
Candidate artifact, transport, and durability follow-up for `task_d3216b17adf6`
is recorded with commands, exits and byte digests.
[Phase 8 acceptance](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase8-logical-sync/report.md)

## §18 Case 2 research-project baseline (2026-11-29)

Two isolated replays on `d86fb86` matched the synthetic input, normalized
WorkItem graph and schedule, and Workflow report digests. The CLI created a
three-level native outline, exercised a cross-project readiness change, and
persisted a single native plan. Cycle and stale-revision attempts exited with
unchanged Vault bytes. The public `--unit` routes rejected the native UUID for
Focus and Evidence. The legacy WorkUnit recorded both and recovered them
after restart. The [Case 2 report and raw logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/research-project-case2/report.md)
also record the remaining assertions for Phase 4 blocks and Focus and the
Workflow Artifact association.

## Linux installation lifecycle preflight (2026-11-30)

On Linux AArch64, source baseline `8518291289b79f4d3c6bf3c532b9f57cc331598a`
passed clean Cargo installation, a same-version replacement of the Phase 0
binaries, repeat installation, and Cargo uninstall and reinstall in a
disposable workspace. Configuration and Vault digests were unchanged, and
timer and workflow history remained readable. The archive extraction test
overwrote a preexisting destination file. Cargo uninstall left the generated
user unit in place, and the isolated systemd user-manager probe failed before
service startup. Final service lifecycle and release acceptance remain open.
See the [replay, report, and raw evidence](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase8-linux-install/report.md).

## Phase 2 joint acceptance (2026-11-28)

On Linux AArch64 (20-core Cortex-X925/A725, 120 GiB RAM, Rust 1.100.0), branch
`MCB-SMART-BOY/phase2-joint-acceptance` integrated the accepted Phase 2
successors (`#54` `3f0fd95`), all slices from product preflight `ca20ceb`
(`#47` explicit migration apply `fef3d7e`, `#25` large daemon calendar IPC
streaming `b529aff`, `#49` TUI calendar Esc-back `f20bdea`, and `#43`
cross-project native WorkItem dependencies `bca1a78`), the §18 10,244-WorkItem
deterministic benchmark fixture (`#40` `7174e31`), and the Daemon
query-snapshot cache with canonical Vault identity `(canonical_path, dev, ino)`
validation, watched-target startup seed binding, and monotonic generation guards
on watcher drains (`0fc22ca` + `d502ba8` + `841f9da` + `2f7863d`). Runtime
convergence (`f04c9c5`: Application/Action Registry/Effect Receipts) remains
scoped to its dedicated follow-on task.

- **Integrated regressions, slice verifiers & Phase 1 migration (`2f7863d` / `bca1a78`)**:
  All 17 isolated suites exited `0` with temporary `HOME`/Vault copies and
  untouched fixtures: `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` (**820
  tests**, including startup A→B→A seed rejection, symlink/directory rebind,
  and deterministic concurrent cold-load watcher-drain tests), `cargo xtask
  agent validate`, `examples/vault` validation,
  `smoke --sandbox`, `smoke-workflow-history`, `smoke-vault-journey`,
  `smoke-work-query` (including `#54` dual-route cross-filter A/B marks,
  hidden-mark guards, external edit rejection with zero writes, and fresh
  re-mark publish), `#43` `evidence/native-workitem-dependencies/verify.mjs`
  (`explicit-vault` + `default-daemon`), `#47` `workitem-migration-apply` and
  `workitem-migration-preview` verifiers, `mcbtodo-vault` migration
  fault-injection tests, 10,244-WorkItem `native-migration-replay.sh`,
  `#25`/`#49` standalone and Daemon-connected Calendar PTY cross-month Esc-back
  & `28×6` resize checks on the 10,244-WorkItem Vault, Chief's `#25` historical
  month replay on release SHA `bca1a78` (`2022-06` 2 frames / 508 rows,
  `2020-01` 2 frames / 336 rows, real PTY, legacy Day/Week clients, and Vault
  digests), the 16-check mixed v1/v2 fixture + 17-action personal todo path
  verifier, and the default-Vault symlink-rebind repro (`exit=1` before
  `d502ba8`, `exit=0` on `2f7863d`).
- **§18 10,244-WorkItem performance & >50 ms P95 fix**: On the deterministic
  10,244-WorkItem dataset (`normalized_tree_sha256 = 8e7d8daa…`, `as_of =
  2027-02-05T02:00:00Z`, `Asia/Shanghai`), index/snapshot build (`Vault::load`,
  n=20) measured P50 **150.527 ms** / P95 **152.736 ms**, and warm in-process
  queries across 8 hot queries (`today`, `overdue`, `next`, `waiting`,
  `completed`, `project_harbor_open`, `text_search_needle`, `grouped_open_hot`,
  n=100 each) measured **1.529–3.464 ms P95**. On baseline `7174e31`, Daemon
  IPC (`daemon_client::query_work_items`, n=30) measured **157.927–178.694 ms
  P95** (and CLI `--daemon`, n=20, **183.302–188.312 ms P95**) because the
  Daemon reloaded `Vault::load` from disk on every IPC query and `VaultWatcher`
  did not watch `work-items/`. Adding `QueryCache` with immediate `inotify`,
  canonical Vault identity validation, watched-target startup seed binding, and
  monotonic generation advancement on watch/identity events (`0fc22ca` +
  `d502ba8` + `841f9da` + `2f7863d`) reduced Daemon IPC P95 to
  **8.787–12.293 ms** (n=50) and CLI `--daemon` P95 to **13.145–20.474 ms**
  (n=20) while preserving bit-identical `page_sha256` digests and immediate
  read-after-write/rebind/concurrency/error consistency.
- **Deferred to Phase 3/4**: Runtime convergence (`f04c9c5`), unified command
  palette / action registry, body full-text/FTS5 search, archive
  unsealing/tombstones, inbox-linked v1 Task migration, native WorkItem
  calendar time-blocking / recurring rules / focus timer & workflow triggers,
  incremental single-file index updates, and non-Linux daemon parity.
  [Phase 2 joint acceptance report and raw logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase2-joint-acceptance/report.md)

## Native WorkItem performance fixture (2026-11-25)

The §18 fixture produced 10,240 native WorkItems, four legacy controls and five
Projects in two isolated Vaults with equal normalized tree digests. The rebuilt
Linux AArch64 #34 release CLI exported the full native and mixed WorkItem UUID
sets, and its MCP project tool exported all five Project UUIDs. A real PTY
verified calendar, search and focused Outline output. The pinned fixture and
replay instructions are in the [benchmark guide](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/benchmarks/native-workitems/README.md).
Performance thresholds and post-write timings are evaluated against the joint
Phase 2/3/8 candidates.

## Workspace source audit (2026-11-23)

This review traced the checked-out source. The CI runs and smoke results
recorded below retain their original scope and dates. The current route and
platform summary lives in the [architecture overview](architecture.md).

### Read-only projection snapshot contract and exporter (2026-12-15)

The v1 read-only projection contract, JSON Schema, complete example, and
consistency vectors are in
[docs/contracts](../contracts/mcbtodo-projection-v1.md). `mcbtodo-vault::projection`
exports the six Vault document kinds through the existing `Vault::load`
validation, acquires a shared lock only on an already existing
`.mcbtodo-vault.lock`, verifies document paths and exact source revisions with
bounded retries, and atomically publishes `manifest.json` and `records.ndjson`.
It never writes business Markdown or displays SQLite execution state, and Vault
identity requires explicit `projection init-vault-id`. Tests cover fixture
export matching the committed example byte-for-byte, deterministic repeated
export, change detection, duplicate/dangling/invalid-metadata rejection without
publishing, atomic replacement preservation, explicit identity initialization,
lock cooperation, retry/failure on unstable reads, JSON Schema validation of
example/vectors, and expected invalid-vector diagnostics. CLI integration tests
cover the explicit command and diagnostic codes.

On Linux AArch64 with Rust 1.100.1, `cargo xtask check` passed all formatting,
clippy and workspace tests; `cargo test --locked --workspace` reported 757
passed and 0 failed; `cargo xtask agent validate` reported the registry valid;
and `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate`
reported the example Vault valid. The phase 2 independent Meros consumer
prototype is not part of this change and remains unverified.

### Meros Stage 3 adapter evaluation (2026-12-15)

The experimental `mcbtodo-meros-adapter` workspace member adds a direct
crates.io `meros-core = "0.3.0"` dependency (registry and checksum entries in
`Cargo.lock`, with 15 transitive `meros-*` crates). It builds a disposable
read-only Meros `Store` from contract v1 snapshots, mirrors the domain
`TaskGraph` graph query, and prototypes candidate ownership/acyclicity checks
in one transaction. Vault remains authoritative and no application or write
path depends on the adapter. Full dependency, license, API-gap, duplication
and go/no-go evidence is in [the Meros integration assessment](meros-integration.md).

On Linux AArch64 with Rust 1.100.0 and 1.100.1, the 16 adapter tests passed
(9 constraint tests, 5 graph parity tests, 2 snapshot vector tests);
`cargo xtask check` passed formatting, clippy and workspace tests; workspace
tests reported 773 passed and 0 failed; the example Vault validated;
`cargo package --workspace --exclude mcbtodo-xtask --locked --no-verify`
packaged the adapter and all workspace crates; `cargo xtask
verify-crate-packages` verified Apache-2.0 metadata and `LICENSE` archive
entries for 17 publishable crates; and `cargo publish --dry-run --locked
--no-verify -p mcbtodo-meros-adapter` completed the upload dry run. Native
macOS/Windows checks, CI runners, release binary packaging and sandbox/systemd
smoke were not run for this change.

### Meros Stage 3b-1 adapter closure (2026-12-15)

Phase 3b-1 keeps the adapter experimental and observation-only. The workspace
now exact-pins `meros-core = "=0.3.0"` with an upgrade-review comment in
`Cargo.toml`; `Cargo.lock` remains at `meros-core` 0.3.0 with all 16
`meros-*` packages from the crates.io registry with checksums. Meros
attribution is recorded in `docs/third-party-notices.md`, linked from
`docs/README.md` and `docs/licensing.md`, without changing the root `LICENSE`.
Linux CI explicitly runs the adapter tests and `xtask/tests/dependency_boundary.rs`
in the Rust 1.100.0 workspace job; the guard test checks the adapter normal
dependency allowlist/registry source, rejects any production dependency on the
adapter, checks all `meros-*` lock entries, and includes negative fixture
assertions.

On Linux AArch64 with Rust 1.100.0, formatting, clippy for all workspace
targets, workspace check all targets, `cargo xtask check`, adapter tests (16
passed), xtask tests (20 passed, including 3 boundary guard tests), workspace
tests (776 passed, 0 failed), `cargo xtask verify-crate-packages` (17 crates),
`cargo package --list` and the adapter publish dry run all passed. Production
package trees contain no Meros dependency; macOS/Windows checks, remote CI
runners, release binary smoke and sandbox/systemd smoke were not run for this
follow-up.

### Meros production WorkUnit graph integration M1/M2 (2026-12-17)

The adapter is now wired into the Daemon WorkUnit graph read path through the
default-enabled optional `meros-graph` feature on `mcbtodo-application`,
`mcbtodo` and `mcbtodo-daemon` (`client`/`tui` keep the feature off). Vault
exports and single-shot graph queries use `CapturedProjection`.
`ProjectionConsumer` handles full snapshot identity, replay and updates.
The Daemon now shares a verified Vault session between business commands
and the owner thread's live dependency graph. See the
[integration notes](meros-integration.md) for the feature switch, invalidation
and fallback behavior. The store remains disposable and Vault owns writes.

The initial M1 and M2 checks follow. On Linux AArch64 with Rust 1.100.1, formatting, default and feature-off clippy
all workspace targets, default workspace tests (802 passing results, 0 failed),
feature-off workspace tests (798 passing results, 0 failed), adapter tests (31
passed), dependency-boundary tests (3 passed), `cargo xtask check`,
`cargo xtask verify-crate-packages` (17 crates) and the adapter publish dry
run passed. Application/daemon publish dry runs require the adapter to be
published first; macOS/Windows checks, remote CI, release smoke and M3
persistence were not run. Details and evidence are in the [Meros integration
assessment](meros-integration.md#7-production-workunit-graph-integration-2026-12-17).
### Explicit WorkItem migration (2026-11-27)

On Linux AArch64, an isolated Phase 1 Vault migrated selected v1 Tasks and
WorkUnits under a reviewed plan. CLI and MCP agreed on the WorkItem
projections after reopen and restore. The checks covered byte-exact v1
archives, retained Workflow history and proposal records, completion trigger
delivery, and rollback. A fixture process exited between v1 removal and v2
publication. Separate injected apply and rollback I/O failures exercised the
reported transaction and recovery path. The fixed inputs, raw log locations
and coverage boundaries are in the [acceptance report](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/workitem-migration-apply/report.md).

### Native WorkItem dependency editing (2026-11-25)

An isolated Linux AArch64 run added and removed dependencies across Projects
through CLI and Outline in both explicit Vault and temporary default Daemon
sessions. A connected PTY rejected an outdated Outline revision after an
intervening CLI write. Vault byte hashes, inodes and modification times
matched before and after the rejection. The mixed-schema and legacy workflow
regressions passed, along with workspace smoke, example Vault validation and
the 771-test workspace check. Commands, outcomes and local PTY evidence are
indexed in the [acceptance report](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/native-workitem-dependencies/report.md).

### WorkItem migration preview (2026-11-25)

On Linux AArch64, the fixed mixed Vault returned byte-identical previews.
Vault tree and content hashes matched before and after both successful
previews and error paths. Mixed CLI and MCP reads matched the accepted
unified reader. The fixture verified published workflow revisions,
completion facts, Evidence, trigger progress and proposal revisions
across preview and backup/restore. The workspace check passed. See the
[acceptance report](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/workitem-migration-preview/report.md) for
the fixed inputs, test commands and compatibility scope.

### Graph dependency commands (2026-11-23)

`a` and `:graph add-dependency` produce the same review for the selected
prerequisite UUIDs and focused target. `d` and `:graph remove-dependency`
share the removal path. The regression compared rendered previews. The
Linux socket test opens the review from the command prompt and verifies that
the submission carries the reviewed revision and that the frontend reports
the revision conflict. On Linux AArch64, all 13 Graph tests, the 718-test
workspace check, and the example Vault validation passed.

### Background Outline reads (2026-11-23)

The connected TUI loads Outline and document search rows on a background
thread with one outstanding display request. It discards invalidated
replies and uses the selected document UUID when new rows arrive. A
controlled socket test holds a reply while the terminal processes commands,
then verifies that an obsolete reply cannot populate the time-block
editor or replace the selection. Other projections and some explicit
actions still perform synchronous reads. On Linux AArch64, `cargo xtask
check` passed 718 tests. The example Vault and sandbox smoke passed.

### Deadline command dispatch (2026-11-23)

The TUI prompt `:deadline` and menu key `Space d` now dispatch the same
typed action for the focused document UUID. Enter still submits the
reviewed revision. The command-dispatch regression failed before the
implementation and passes now. The Linux socket test drives the prompt
against a server-only document and checks stale revision rejection,
refresh and explicit resubmission. On Linux AArch64, all 16 deadline
tests passed, `cargo xtask check` passed 717 tests, and the example Vault
validated.

### Shared Outline client (2026-11-23)

`mcbtodo outline --daemon` and the connected TUI call the same Outline
query in `mcbtodo-client`. Plain `outline` still reads the local Vault.
CLI integration tests cover a disconnected service and rejection of an
explicit Vault with `--daemon`. The sandbox smoke test connects both
frontends to a real Daemon, checks the same project before and after a
Daemon restart, and exercises external edit, validation failure and repair
in the TUI. On Linux AArch64, `cargo xtask check` passed 716 tests,
the sandbox smoke passed, and the example Vault validated.

### Terminal client extraction (2026-11-23)

`apps/mcbtodo` assembles the default terminal session from `mcbtodo-tui`.
The CLI and terminal session share Daemon calls and proposal operations
through `mcbtodo-client`. The terminal command tests exercise the same
workflow view, Settings and timer actions through the prompt and other
input paths. The default Cargo member and installed executable are unchanged.

On Linux AArch64, all 166 TUI tests and `cargo xtask check` passed. Sandbox
smoke with locally built binaries exercised clean-home TUI startup, Settings,
interactive proposal approval and Daemon/Worker execution. The example
Vault and all 15 publishable crates passed the example and package metadata
checks. macOS AArch64 and Windows x86-64 cross-checks passed for `mcbtodo`,
`mcbtodo-client`, and `mcbtodo-tui` with warnings denied and the pkg-config
SQLite path. Native execution on those targets was outside this run.

The default Linux terminal session starts with a service projection cache.
Projection queries are synchronous. The connected TUI polls the service's
Vault change marker in the background. External Vault and non-Linux
terminal sessions load local snapshots.
The shared client contains local proposal storage and the terminal crate
handles confirmation. GUI integration and the external plugin contract
remain design targets.

### Runtime and data ownership

| Boundary | Source evidence and regression coverage |
| --- | --- |
| CLI and TUI select different routes | `main.rs::run` uses local `VaultQueries` for CLI calendar, Outline and Graph by default. The CLI test `calendar_explicit_daemon_route_does_not_silently_read_the_local_vault` covers the explicit IPC route with the service absent. TUI startup still calls `Vault::load`. On Linux, `is_daemon_vault` selects `DaemonViews` by canonical default-Vault identity. [CLI entry](../../apps/mcbtodo/src/main.rs), [CLI tests](../../apps/mcbtodo/tests/cli.rs), [TUI entry](../../crates/tui/src/tui/mod.rs), [route selector](../../crates/tui/src/tui/creation.rs) |
| Default-Vault Inbox and Graph use IPC | `Server::reply` handles Inbox triage and Graph preview and confirmation. Socket regressions cover stale revisions, lock conflicts and writes. TUI regressions exercise Inbox and Graph items absent from its startup snapshot. The local Graph cache regression applies to the local route. [Daemon dispatcher](../../apps/mcbtodo-daemon/src/server.rs), [socket tests](../../apps/mcbtodo-daemon/src/server_tests.rs), [Inbox tests](../../crates/tui/src/tui/inbox_tests.rs), [Graph tests](../../crates/tui/src/tui/calendar_tests.rs) |
| Daemon runtime state and Vault data have separate owners | `Server::open` wires workflow and focus repositories. `VaultStore::import_work_unit_completion` publishes through the Vault completion-intent path with workflow delivery disabled for the imported fact. [Daemon startup](../../apps/mcbtodo-daemon/src/server.rs), [Vault persistence](../../crates/vault/src/persistence.rs), [completion journal](../../crates/storage-sqlite/src/completion_journal.rs) |
| Platform gates | Daemon, Worker transport and Linux execution adapters are gated to Linux. The private proposal queue and backup implementation are gated to Unix. Windows tests check explicit rejection and the MCP read-only tool set. Native CI foreground jobs cover selected behavior independently of the cross-target jobs. [Daemon entry](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/apps/mcbtodo-daemon/src/main.rs), [Worker entry](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/apps/mcbtodo-worker/src/main.rs), [protocol client](../../crates/protocol/src/client.rs), [proposal queue](../../crates/local/src/proposal.rs), [MCP tests](../../apps/mcbtodo/src/mcp/tests.rs), [CI jobs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/.github/workflows/ci.yml) |

On Linux AArch64 with Rust 1.100.0, `cargo xtask check` passed with 697
tests. The example Vault validation, sandbox smoke, systemd user service
smoke, and license and archive checks for 13 publishable crates also passed.
Both smoke commands used locally built binaries.

For the default-Vault client boundary, the next migration should route
existing deadline edits through the Daemon using the same application
command as the CLI. Verify stale revisions, writer contention, and reads
from a second client after the write. After the remaining forms source
their data through IPC, move startup validation and change notifications
behind the service so that the default-Vault TUI can run without a local
snapshot. Preserve the separate foreground route for explicit external
Vaults and platforms without the Daemon.

## Defensive code review (2026-11-22)

This review traced Agent dispatch, Worker result admission, backup and
restore, and TUI Settings.

| Production path | Redundancy | Resolution |
| --- | --- | --- |
| [Agent dispatch](../../crates/execution/src/agent.rs) and [AgentPolicy](../../crates/platform/src/agent_policy.rs) | After resolving an exact grant, the Worker checked fixed platform and invocation metadata, unobserved health, and a capability predicate that Codex already enforced at launch. | Resolved. The Worker constructs the authorized adapter. Codex rejects a capability mismatch before launch and the Unix adapter delegates the authorized capability to its authenticated peer. Runtime availability comes from launch or connection. Failure terminates the call. |
| [Daemon Worker runtime](../../apps/mcbtodo-daemon/src/runtime.rs) | `finish_worker` repeated the message variant and Attempt identity checks performed by `accept_worker_message`. | Resolved. Admission constructs a private result for the matching Attempt. Commit still checks cancellation and deadline, validates the result contents, and uses the protected storage transition. |
| [Daemon queue](../../apps/mcbtodo-daemon/src/runtime.rs) | The launch path rechecked Worker capacity after claiming an Attempt, although the same loop already required an empty slot before selecting the run. | Resolved. The Daemon uses the slot directly for wake-up and before selecting pending work. Busy runs remain queued with no new Attempt or budget reservation. |
| [Worker framing](../../crates/protocol/src/worker.rs) | Validation built an intermediate JSON tree for the entire message, including script and executable bytes. | Resolved. The codec checks the typed message fields directly and bounds serialization before writing the frame. The v2 wire format retains revision and Attempt constraints, size limits, and supervisor identity comparison. |
| [Backup](../../apps/mcbtodo/src/backup.rs) and [Vault persistence](../../crates/vault/src/persistence.rs) | Staging validation loaded Markdown again if the event database had a pending completion. | Resolved. One validation operation loads Markdown and checks the pending event against that snapshot. SQLite recovery still uses a disposable copy. |
| [Codex configuration](../../crates/execution/src/codex_host.rs) | Oversized configuration reached the UTF-8 decoder and TOML parser before being rejected. | Resolved. The size check precedes decoding. Doctor exercises the oversized case without launching a process or connecting to the model endpoint. |
| [Codex launch](../../crates/execution/src/codex_host.rs) | The Worker connected to the model endpoint before checking it could prepare the local sandbox. | Resolved. Sandbox preparation succeeds before the model connection. An extracted Worker under `/tmp` is rejected without contacting the endpoint. |
| [Unix Agent](../../crates/execution/src/unix_agent.rs) | The stricter `0o077` mask already covers the `0o022` part of `owned_and_protected`. | Resolved. The socket root checks directory type, owner and the strict mask directly. Intermediate-directory checks and socket peer authentication still apply. |
| [Agent port](../../crates/ports/src/lib.rs) | Unix Agent parsed workflow `Scalar` values, converted them to JSON values, then had the host decode them as `Scalar` again. The two adapters also had separate scalar output parsers. | Resolved. Both adapters use the port's typed values and its duplicate-key rejecting output decoder. The host still checks the declared workflow output ports before committing. |
| [Doctor](../../apps/mcbtodo/src/doctor.rs) | Doctor inspected `config.toml` before the platform opened and verified the same file. | Resolved. Doctor and Settings use the platform's optional configuration reader. The opened file still undergoes regular-file and ownership checks. A dangling symlink is reported as an error. |
| [Agent discovery](../../crates/client/src/agent_discovery.rs) | Doctor summarized configured providers from the policy and passed a separate Codex-present flag to preflight. Settings later reused the discovery result and performed the installation preflight on every open. | Settings and doctor share a typed policy summary. Settings shows the defaults and grant counts. Doctor performs the local installation diagnosis on request. The Linux Codex editor shares configuration validation with the Worker. |
| [TUI keymap](../../crates/tui/src/tui/keymap.rs) | Default characters, normalization targets, and view scope were maintained separately. | Resolved. One binding table per scope supplies defaults, normalization, and the editable labels. Input and shortcut hints share the saved keymap. |
| [Settings persistence](../../crates/platform/src/lib.rs) | The preferences and keyboard pages maintained separate snapshots and decided independently when to encode a replacement. | Both pages use `ConfigSnapshot` to hold the original text and parsed baseline for their own file. The snapshot skips encoding on unchanged saves and uses the shared publisher to detect comment-only edits. |
| [Keyboard configuration](../../crates/tui/src/tui/keymap.rs) | The loader counted and extracted characters from strings. The keymap tests used a separate filesystem reader. | The TOML codec reads and writes `char`, and one keymap validator handles control characters, contextual collisions, and reserved actions. Configuration tests load through the production workspace API. |
| [Configuration reads](../../crates/platform/src/lib.rs) | Preferences, key bindings, and Agent configuration maintained different Unix file-opening paths for the same directory and file checks. | One descriptor-relative Unix reader enforces each file's permissions, link checks, and byte limits. Higher layers parse their own configuration. |
| [Settings form](../../crates/tui/src/tui/settings.rs) | Navigation and rendering depended on enum discriminants matching the separately declared display order. Each page also derived its own save status. | Both layers use the form's field order. The config publisher reports whether it wrote replacement bytes for either page. |
| [TUI startup](../../apps/mcbtodo/src/main.rs) and [Settings](../../crates/tui/src/tui/settings.rs) | Invalid preferences at startup required a manual repair even though the Settings form already supported replacement. The form also held a second timezone value. | Startup passes the captured file to the shared Settings form before opening the Vault. The form keeps the timezone as editable text and parses it on save. The PTY smoke verifies cancellation, invalid input, and continuation with the repaired timezone. |
| [Settings input and feedback](../../crates/tui/src/tui/settings.rs) | The preferences form and its caller reinterpreted the same key and translated save and reload actions between two enums. Save feedback once depended on the on-disk baseline. | Startup repair and Settings share one mapping for common editor keys. The active page accepts saves only when editable. Save feedback compares the saved timezone with the active Vault timezone. |
| [Settings commands](../../crates/tui/src/tui/mod.rs) | Four separate handlers checked that the Settings overlay was active before opening a subpage, saving, or reloading. | One dispatcher applies Settings commands to the active form. Preferences, keyboard bindings, and passive Agent discovery retain their own read and update paths. |
| [Settings read errors](../../crates/tui/src/tui/settings.rs) | A keymap read error left the preferences page active, where Enter still targeted `config.toml`. | Both editors present read errors on the page that owns the file. Keyboard keeps the preferences draft and retries its own file on F5. |
| [Startup view](../../crates/tui/src/tui/mod.rs) | An unreadable `last-view` blocked TUI startup, and every terminal handoff attempted to record the view. | Startup shows Month with a notice so the restore preference can be changed in Settings. The TUI writes `last-view` on normal exit. The `:view` command, its usage text, and `last-view` share saved view names. |
| [TUI palette](../../crates/tui/src/tui/theme.rs) | `MCBTODO_TUI_THEME` duplicated the saved theme preference. An invalid value blocked startup. | Settings and `config.toml` own palette selection. Startup and settings saves use the same `NO_COLOR` rule for the rendered palette. |
| [Codex handshake](../../crates/agent-codex/src/lib.rs) | The client compared platform and home metadata even though the Worker owns process isolation and the scratch environment. | Resolved. The handshake checks the response and the negotiated behavior used by the adapter. The Worker continues to enforce isolation. |
| [Agent execution](../../crates/execution/src/agent.rs) | A message substring was used to classify a missing policy. | Resolved. The optional policy reader distinguishes absence from errors. A transport error containing those words keeps its own classification. |
| [Worker Agent execution](../../apps/mcbtodo-worker/src/linux.rs) | The execution layer wrapped an uncertain outcome in a generic error, and the Worker downcast the error to recover the state. | Resolved. Execution returns an explicit disposition. The Worker's uncertainty result includes the matching Attempt and the selected host adapter's ID. |

The CLI reads `config.toml` once during TUI startup and opens Settings for
repair if the readable contents are invalid. Settings edits the time
zone, startup view, and theme from a fresh draft on each visit. The platform
save API compares the baseline, skips unchanged writes, and atomically
publishes edited preferences. A successful save updates the palette in the
current session unless `NO_COLOR` is active. Restart applies the
saved timezone and startup view.
On Linux, the same draft edits `worker_slots`. The Daemon reads the saved
limit at startup and gives `--worker-slots` precedence. If preferences cannot
be loaded, the Daemon logs the cause and uses one slot. Workspace validation
still reports an invalid configuration.

F2 opens the Keyboard page. It applies successful saves immediately and
preserves the preferences draft. Both preferences and keyboard bindings use
the platform's configuration publisher and compare file text, including
comment-only intervening edits. An explicit replace action can repair a
readable invalid keymap or a preferences file broken during a running session.
F5 reloads the current page in place. An unsuccessful read preserves the draft
and focus. A conflicting save reports how to reload.

F3 opens the Agents policy summary and default-route editor. On Linux, F6
edits the selected configured Provider's socket path, and F4 opens the Codex
parameter editor. A successful save is read by future
Worker attempts, and returning to preferences restores its focused field
and draft. Agent authorization and runtime dispatch continue through the
existing policy and Worker. During a
running session, a preferences read
error is displayed on the preferences page. Keyboard and Agents use their
own configuration reads. Startup repair uses the preferences editor directly
and handles only preferences commands.

The TUI's second [Vault read at startup](../../crates/tui/src/tui/mod.rs) closes
the gap before watcher registration. Vault rechecks revision after staging
because an external editor can write while mcbtodo stages its update. Worker
and Daemon deadlines cover different points in the execution lifecycle. The
backup path identity checks need a separate review of symlink and rename
handling before consolidation. Manifest integrity, SQLite integrity, and
completion-event validation cover different properties of a restored bundle.

## Resource scheduling review (2026-11-22)

The Daemon owns one shared `WorkerSlot` for Script and Agent execution.
The loop uses the same slot state to compute queue wake-up and to select pending
work before any claim. The launch-time admission check and the public capacity
types were removed. The current Worker supervisor owns the only capacity.

The [Daemon regression](../../apps/mcbtodo-daemon/src/agent_budget_tests.rs)
holds a real Agent Worker open, observes that a second run stays pending with
zero Attempts and zero budget usage, and verifies one successful dispatch once
the slot is released. The interrupted run records `outcome_unknown`. Durable
claims, Agent budget reservation, Provider authorization, deadlines, cancellation,
and result admission remain owned by their existing layers. Resource scheduling
beyond the single shared slot is planned.

## Bounded worker concurrency follow-up (2026-11-23)

The Daemon now owns a bounded `VecDeque` of supervised Worker slots. The
default remains one slot. `mcbtodo-daemon --worker-slots` accepts values from
1 through 4. Script and Agent attempts use the same durable queue, policy,
budget, Start fencing and result-admission boundaries across all slots, while
each slot has independent cancellation and process supervision.

Focused regressions cover the capacity boundary and recovery behavior. An
occupied slot leaves the next Agent run pending without an Attempt or budget
reservation. Two occupied slots can execute independently and cancellation of
one does not cancel the other. Restart recovery fences both Started Workers as
`outcome_unknown` while preserving pending work. The workspace check and Linux
sandbox and systemd smoke checks also exercise the resulting runtime.

This verifies local bounded concurrency. A general `ResourceScheduler` with
cross-provider priority, resource quotas, fallback or health-based selection
is still planned.

## Runtime Phase 1 Scheduler extraction (2026-11-25)

The daemon now keeps queue selection in an internal Scheduler. It performs
bounded keyset scans over the existing SQLite due-time index, freezes each
sweep at its insertion watermark, and rotates Host, Script, and Agent
eligibility. A full Worker set leaves Script and Agent runs pending without an
Attempt or Agent budget reservation. Host transitions that are deterministic
from durable history can continue while the Worker set is full.

At that commit, the Scheduler owned eligibility, admission order, injected
wall-clock reads and bounded fairness. Runtime still owned durable step
publication, approvals, authorization, Agent budget transactions, completion
and dependency delivery, dedupe, IPC decisions, and Worker result fencing.
Focused tests cover due-time boundaries, pages of blocked work, capacity
release, class rotation, and restart-safe occurrence delivery.

## Runtime Phase 1 WorkspaceService extraction (2026-11-25)

The daemon loop now owns a `WorkspaceService` alongside Workflow Runtime.
WorkspaceService registers the Vault watcher before the initial load and
publishes the loaded Vault, its Reminder definitions, and their generation
together after successful validation. Invalid edits advance the IPC watch
version while the published snapshot and generation remain stable.

On Linux AArch64, a synthetic Vault regression verified that a valid edit
publishes a new snapshot, an invalid edit preserves the last valid snapshot
and Reminder definitions, and a later repair clears the error and advances
the generation. A temporary daemon process with its own HOME verified the
existing `VaultWatch`, Outline, and DocumentSource IPC responses before and
after repair and a project directory move. The same process verified that
a new due Reminder waits for successful validation, then enters the durable
Inbox and reaches a test `notify-send` helper. Follow-up edits in the moved
directory also invalidated the watch version.

## Workflow Application migration (2026-11-25)

This slice starts from the jointly accepted Runtime commit `857c7993`. The
Application command service owns run submission, cancellation, approval,
operator reconciliation, inspection, and schedule registration. `WorkflowExecution`
loads the fixed revision and durable trace, advances Host steps, prepares Worker
dispatch, and interprets admitted results. The daemon adapts the legacy IPC,
selects available work, controls Worker processes and deadlines, and releases
Start after the store records Started. SQLite retains the existing schema,
transaction scope, and full Attempt binding checks.

| Entry | Existing route and verification |
| --- | --- |
| CLI | `workflow run`, `inspect`, `resolve`, `runs`, `trace`, `artifact`, `approve`, `reject`, `cancel`, `authorize-script`, `revoke-script`, and `schedule` use legacy IPC. The CLI approval test requires `--review` before contacting the daemon. `smoke-workflow-history` resumes a waiting run across a daemon upgrade. The acceptance record distinguishes command contract coverage from process-level coverage. |
| TUI | The Workflow view supports list pagination, details, trace and step navigation, and approval or rejection after confirmation. `workflow_tests.rs` exercises displayed run and token binding, pagination, trace navigation, and confirmation via the shared client. |
| MCP | `propose_workflow_draft` queues the exact graph and source snapshot. The MCP integration test verifies that repeat submissions preserve the proposal ID and revision. The sandbox smoke exercises TUI approval and verifies that publication leaves script authorization and execution pending on their independent CLI routes. |
| Proposal review | CLI exposes `proposal list`, `show`, `apply` and `reject`. TUI provides the Proposal list, review, and confirmation. `smoke-vault-journey` checks CLI capture, MCP intake, TUI approval, stale Inbox revisions, and preserved proposals after backup and restore. |

`workflow_command_contract_is_shared_by_application_and_legacy_ipc` drives
the same cases through direct Application calls and IPC frame round trips.
SQLite and daemon tests cover Attempt fencing, result rollback, Worker
capacity, deadlines, and budget recovery. Proposal review, `Applying`,
and file persistence remain in Client. Its submission, reviewed apply, and
file locking paths are the entry points for the follow-up slice. The run
manifest records the pinned commits, executable hashes, commands, and
native platform. [Acceptance record](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/workflow-application/REPORT.md)

## Release preparation refresh (2026-11-23)

The current workspace passed the first-release package preparation checks on
Linux AArch64. `cargo package --workspace --exclude mcbtodo-xtask --locked
--no-verify` created archives for all thirteen publishable packages in a fresh
target directory. `cargo xtask verify-crate-packages` confirmed Apache-2.0
metadata and an archived `LICENSE` entry for every package. The online
`cargo publish --dry-run --workspace --locked --no-verify` reached the upload
stage for all thirteen packages and skipped the uploads because it was a dry
run.

This verifies package creation, workspace metadata, and the local publication
path. It does not publish any crate, create a GitHub Release, or establish
that a package can be built from crates.io after its workspace dependencies
have been published. Publication remains a separately authorized operation
that must follow dependency order.

## Native CI verification follow-up (2026-11-23)

GitHub Actions run `45086065249` exposed three environment-specific issues in
the previous `main` revision. The Linux jobs attempted to install `nushell`
from the Ubuntu 24.04 apt sources, which do not provide that package. The
macOS CLI tests revealed that Inbox capture published through the original
Vault path after locking and canonicalizing the workspace, so a temporary
directory whose path was not canonical failed the platform path invariant. The
Windows MCP test expected the Unix tool set even though Windows intentionally
exposes the read-only tool set.

The subsequent fixes addressed those findings. CI installs Bubblewrap
from apt and installs the pinned Nushell `0.107.0` release binary for each
native Linux architecture after verifying its SHA-256 digest. Inbox capture
publishes through the canonical root held by the active Vault lock. The MCP
tool-count assertion follows the platform capability boundary.

Local verification passed after these changes:

- `cargo xtask check`
- `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate`
- the two previously failing macOS CLI tests
- the Windows MCP tool-count regression
- shell syntax and diff checks for the CI installer

GitHub Actions run `45089026032` passed the native macOS ARM64 and Windows
x86_64 CLI, TUI, Settings and Vault jobs, along with both cross-target build
checks. The Linux jobs still failed. AArch64 timed out waiting for the Worker
crash fixture. The x86_64 package smoke reported an unexpected terminal run,
and run `45086966515` recorded Bubblewrap's loopback namespace setup failing
with `Operation not permitted`.

The Worker crash and cancellation fixtures now wait for an observable write
in the sandbox before injecting the fault. Their Bash scripts use built-ins
to keep the attempt open. The old `sleep` loop was reproduced locally failing
at the sandbox's 64 KiB log limit because `sleep` is absent from that sandbox.
The packaged crash fixture also uses built-ins. The tests still require
`outcome_unknown`, process cleanup and the applicable restart checks.
Failure reports include the Daemon history or the smoke run's first trace to
identify the operation that failed.

GitHub Actions run `45090214588` reproduced Bubblewrap's loopback failure on
both Linux architectures. The ARM64 logs also showed that glibc can list
the in-memory vDSO as an address without a library name. The sandbox now
accepts this address-only entry without adding a mount. It still resolves
file-backed dependencies through the trusted system path and ownership checks.
The ARM64 loader regression and `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check`
passed locally.

Run `45090905556` reproduced the namespace failure before the Rust build
on both hosted Linux architectures. Both runners reported Ubuntu's
AppArmor user namespace restriction enabled. CI now loads a profile for
the system Bubblewrap binary on affected GitHub-hosted runners and reruns
the same unprivileged namespace probe. CI requires the sandbox integration
tests to execute. Run `45091033055` passed both Linux jobs, including sandbox
tests against extracted release archives, both native macOS and Windows CLI
and Vault jobs, and both cross-target checks.

The packaged Worker smoke requires the expected script exit code and
checks that the ungranted Agent run reaches revision authorization without
contacting the Agent provider. The updated smoke passed with freshly
extracted Linux AArch64 binaries locally and on Linux x86_64 in run
`45091408663`. The ARM64 job in that run stopped at a Daemon test fixture
that could break the Prepare pipe before the supervisor observed Worker exit.
The fixture now preserves the pipe on a separate inherited descriptor while
its descendant holds stdout. The exit assertion, attempt invalidation,
empty history, and descendant cleanup assertions still run.

CI run `45091917141` passed both Linux jobs, both native foreground jobs,
and both cross-target checks after the fixture fix. Release preparation run
`45091524686` passed both Linux artifact smoke jobs and crates.io package
validation, including the publication dry-run.

The Worker Settings update passed `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check`
on Linux AArch64 with 668 tests and no skips. The debug-binary sandbox smoke
edited the slot count in a pseudoterminal and verified the saved configuration.

## Background service and terminal client (2026-11-23)

At the initial terminal-client milestone, `mcbtodo-daemon` owned the timer
and workflow runtime. The TUI used the same
authenticated workspace socket for timer and workflow requests. A missing
or refusing socket prompted the user to start the service. Each input action
sent a single request. At that point, calendar and task views still read the
Markdown Vault using the existing snapshot and revision rules.

On Linux AArch64, `cargo xtask smoke-systemd --bin-dir target/debug` started a
transient user service with a temporary workspace. The timer advanced after
the first TUI process quit, and a second TUI displayed the same session ID.
The existing forced-restart scenario recovered that session at its last
checkpoint and verified the Markdown and JSON focus reports. The sandbox smoke
also verified the TUI startup and the service hint with an empty `PATH` and
no daemon. Workspace verification passed 668 tests.

CI run `45092935586` passed all six jobs for the terminal-client change.
On the Linux AArch64 development host, `cargo install --path` installed the
client, Daemon, and Worker under `~/.cargo/bin`. The user unit started the
installed Daemon and was enabled for login. Two TUI instances opened outside
the checkout, read the timer status, and quit while the same Daemon PID stayed
active. `cargo xtask smoke-systemd --bin-dir "$HOME/.cargo/bin"` verified timer
continuity and forced-restart recovery in an isolated workspace using those
installed binaries.

The single `cargo install --git` command in the systemd guide also installed
all three packages from GitHub commit `54c6bde` into an isolated Cargo root.
The sandbox and systemd smoke commands passed with that root's `bin`
directory. The systemd smoke verified that a second TUI could reopen the
same timer session and that the service recovered it after a forced restart.

On Linux, the TUI now sends default-Vault Task captures to the Daemon. The
IPC regression verifies lock contention, stale Project revision rejection,
and rejection of a second submission using the same Task UUID. The TUI
regressions cover the service-absent hint, an interrupted response without
replay or local publication, and offline capture against an external Vault.
The AArch64 systemd smoke drove the real TUI Task form and read the resulting
Task from the isolated Vault.

On 2026-11-24, the delayed Outline regression reproduced a lost Task capture
when the Outline and capture shortcuts arrived together. The TUI now keeps
that capture pending while reading the daemon snapshot asynchronously. The
regressions exercise input during the read, rejection of an invalidated reply,
UUID-based focus after reordering, removal of the original Project, and
cancellation. The Task form shows the Project title and submits the UUID and
revision from the same snapshot. The Linux AArch64 debug systemd smoke covers
the rapid first capture in a real PTY, then saves Outline, restores it after
stopping the isolated service, and saves Day. It explicitly starts a new
transient unit for the same workspace and verifies that the next TUI restores
Day and can read the captured Task.

The standalone WorkItem integration extends the Linux debug PTY checks to
both explicit and default Vaults. Fresh CLI and TUI processes reopen the
captured rows, and the smoke compares UUIDs and revisions with the published
Markdown and checks the original v1 fixture bytes. Selecting a WorkItem in
Outline leaves Project-only Task capture unavailable. The systemd check also
exercises CLI rejection while the daemon is stopped and verifies the same
WorkItem revisions after restarting the service. Vault and IPC regressions
cover root alias retargeting and nonblocking writer contention respectively.

### Recursive WorkItem capture, 2026-11-25

The candidate extends the standalone capture commit
`a5cb0f1ef5e4bc359125c2fb353c66e79988f1f4`. Vault regressions reject
self-parenting, missing parents, a Project as a parent, a mixed v1/v2 cycle,
an invalid legacy WorkUnit parent and a conflicting Project declaration.
The longest domain test resolves a 20,000-item parent chain. Scoped writes
reject stale target revisions and conflicting UUID retries, while exact
retries confirm the original document. Application tests compare Outline
and UUID lookups for native and legacy items. The TUI test checks that a
stale scoped draft is retained.

The following commands ran on Linux AArch64.

| Command | Result |
| --- | --- |
| `cargo build --locked --workspace --bins` | Passed. |
| `cargo test --locked -p mcbtodo-domain -p mcbtodo-vault -p mcbtodo-application -p mcbtodo-tui -p mcbtodo-daemon -- work_item` | 11 tests passed. |
| `cargo xtask check` | Formatting and Clippy passed. All 753 tests passed. |
| `cargo xtask agent validate` | Agent registry valid. |
| `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | Example Vault valid. |
| `cargo xtask smoke --bin-dir target/debug` | Passed on a serial rerun. An overlapping run passed recursive capture but failed the Workflow worker readiness handshake. |
| `cargo xtask smoke-systemd --bin-dir target/debug` | Passed with disposable transient user units, including service restart. |

Both PTY runs used copies of the regression Vault. They exercised independent
and Project trees, children of v1 Task and WorkUnit, and UUID search and focus
for a leaf at Outline depth six. The CLI checked rejection for an invalid
parent and checked the persisted revisions against all 13 v2 files. All 10
original Markdown files matched their pre-capture bytes in each run.
WorkItem completion and reopening are later slices. This run did not exercise
MCP WorkItem endpoints, cross-platform PTYs, or injected scoped writer failures
such as a lost response or a directory sync failure.

CI run `45095220559` passed both Linux jobs, both native foreground jobs,
and both cross-target checks for default-Vault Task capture.

The Cargo-installed Daemon now ships the user-unit template and can install
it from outside the checkout with `mcbtodo-daemon install-service`. The
Linux AArch64 check installed all three programs into a custom Cargo root
containing a space and `%n`. `systemd-analyze --user verify` accepted the
generated unit with the installed Daemon as `ExecStart`. A repeat install
preserved the existing unit. The systemd smoke exercised the installed
binaries in a transient user unit and verified TUI reopen, Task capture,
timer recovery, and reports. Workspace checks passed 672 tests and the
Daemon's Cargo package listing included the template.

On 2026-11-23, Linux AArch64 testing extended this path to default-Vault
all-day events. The Daemon IPC regression covers invalid ranges, writer-lock
contention, duplicate UUID rejection, and inclusive endpoint persistence.
TUI regressions cover form retention without a service and UUID reporting
after a lost response, with no replay or foreground write. The systemd smoke
created an event through the TUI and read the same busy event on November 30
and December 1 and verified its absence on December 2. CI run `45096863697`
tracks the all-day event change.

The Project and Deadline quick-create forms also use the default Vault's
Daemon on Linux. The IPC test verifies invalid active-period rejection,
writer-lock contention, and duplicate UUID rejection. The terminal smoke
creates both records and reads them back as non-busy calendar entries. A
deadline still creates a Project with a date-only deadline. External Vaults
use the same application command in the foreground.

The Linux default-Vault TUI also saves one-time reminders through the
Daemon. Both the Create menu and `:reminder` use the same form. Timer start
and reminder setup use the service Outline to resolve the selected target.
TUI socket tests cover server-only targets and query failures in Outline and
Day. IPC tests cover offset validation against the configured timezone,
missing targets, writer-lock contention, and duplicate UUID rejection.
The TUI keeps the draft if the socket is unavailable before submission and
reports the UUID if the connection is lost after submission. The Linux
AArch64 systemd smoke exercises the actual form and verifies the scheduled
instant in the durable reminder Inbox with desktop notifications disabled.

The Linux default-Vault TUI loads WorkUnit time-block candidates from the
Daemon Outline projection and sends the chosen row's revision with the write.
The form keeps the opening snapshot across background reloads. Both menus
and `:time-block` open the same picker. Tests cover a candidate absent from the
client's startup snapshot, a concurrent edit, and a disconnected picker with
local WorkUnits available.
The IPC regression checks workspace offsets, reversed intervals, writer-lock
contention, stale revisions, a calendar read from another connection, and
replay of a successful request. The Vault preserves the existing blocks and
Markdown body. If opening the picker fails, the TUI reports the connection
error. If a draft was already open and submission fails before sending, the
form stays open. If the response is lost, the status shows the WorkUnit UUID
and the submitted time range for manual verification. The Linux AArch64
workspace and systemd smoke tests save the block in the TUI and verify the
persisted interval using the calendar command.

The `:create` subcommands and the Create menu now share form dispatch. Tests
submit through both inputs and verify the inclusive Project and event dates,
the focused deadline date, and the selected Task destination and observed
Project revision. The existing reminder and time-block aliases exercise the
same forms. The Linux AArch64 workspace check passed 714 tests, including
175 TUI tests, and the example Vault validated.

The Codex settings codec moved to `mcbtodo-platform`, with the same TOML
format and validation. Worker still checks executable trust before launch.
The CLI `doctor` owns installation diagnostics. The TUI dependency tree
excludes both `mcbtodo-execution` and `mcbtodo-agent-codex`. The Linux AArch64
workspace check passed 714 tests, including invalid and stale Settings
drafts and the installation check that leaves the provider process stopped.

### Shared calendar query over local IPC

The Linux default Vault has a typed calendar query over the existing local
socket. The Daemon loads a fresh validated snapshot in the requested display
timezone and reuses the application projection. The CLI exposes the route
with `calendar --daemon`. The protocol carries an inclusive date window and
returns whole occurrences. As verified on November 25, 2026, the v1
`calendar_stream` request opts in to ordered chunks from the same snapshot
with the existing 64 KiB per-frame limit. The client delivers rows after the
final frame and discards them on a transport or response error. Legacy
`calendar` requests still receive a single frame or the original size error.
New clients fall back once when the old Daemon rejects the new request as
unknown. Protocol and socket regressions cover the four occurrence shapes, immediate
read after publication, recurring events across local dates, invalid windows,
an invalid Vault and oversized results. The systemd smoke reads the events,
Project dates and time blocks saved in the TUI through this route.

The November 28, 2026 Calendar slice moves this query into a background
effect for Month, Week, Day, Agenda and Timeline. Rendering and input reuse a
published result for the current window, timezone and Vault generation. Reload
and Vault changes invalidate it. The socket regression uses two occurrences
with the same document UUID and verifies that selection follows the occurrence
when a refresh reorders the rows. The Linux PTY replay holds a three-frame
Month response while Agenda loads the selected date, then checks the Agenda
after the old response is released. A failed query leaves navigation available
and shows the service error. The prior systemd smoke opens a new TUI on the
continuation day of a saved all-day event and reads it in Day view.

On the November 28, 2026 release-binary replay with 10,240 synthetic WorkItems,
the connected PTY recorded a first-frame P95 of 7.6 ms for crossing into
February, 8.3 ms for opening Agenda and 8.2 ms for returning with Escape.
The corresponding complete-data P95 values were 189.1, 182.7 and 185.5 ms.
The same Vault exercised the three-frame Month response. With that response
held by a relay, `q` exited in 3.2 ms. The measurement scope is this Calendar
slice at the fixed Phase 3 base.

The large-Vault acceptance compares Day, Week, and Month rows with the exact
application projection and drives release binaries in a Linux PTY.
[Item 25 report and reproduction commands](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/benchmarks/calendar-month/REPORT.md).

### Shared Outline query over local IPC

The Linux default-Vault Outline uses the same socket as the calendar. The
Daemon projects one validated snapshot and can send that result in ordered
frames. The typed client publishes rows only after the final frame. Drawing,
selection and Task capture share one result, including the selected Project
revision. The socket regression exercises a multi-frame hierarchy and typed
client assembly. The TUI regression covers stale revision rejection with the
form still open. The systemd smoke reads the captured Task from a second TUI.

Global search filters the same Outline rows by title or source path and opens
the selected UUID in Outline. A regression verifies that a document absent
from the client snapshot is searchable and selectable. An unavailable daemon
produces a dismissible error panel.

### Shared Inbox query and triage over local IPC

The Linux default-Vault Inbox lists entries from one validated server
snapshot through ordered response frames. The TUI uses those rows for
rendering and selection, and builds the Project picker from the server
Outline. The assignment sends the Inbox revision seen when the picker
opened. Vault checks that revision under its writer lock. The daemon
returns a conflict if the lock is busy. The shared writer preserves the
source entry and checks the exact bytes of an existing derived Task before
resuming an interrupted assignment. A published Task alone does not count
as a completed assignment.

The socket regression covers a stale revision, writer contention, a
successful assignment, and a retry after only the Task was published.
The TUI regression exercises a captured entry and Project supplied through
IPC. Connected TUI sessions poll the Daemon's Vault watch status.

### Shared Graph browsing over local IPC

The Linux default-Vault Graph uses the daemon's ordered WorkUnit projection
for rendering, selection, edge navigation, dependency-edit preview, and
confirmed writes. The protocol assembles all response frames before
publishing the graph. The daemon creates preview titles and impact details
from one Vault snapshot; confirmation checks the target Markdown digest,
writer lock, and candidate DAG before publishing. TUI tests cover a WorkUnit
absent from the client snapshot and the remote preview/write requests. Real
socket tests cover a graph larger than one frame, independent clients,
subsequent Markdown edits, dependency preview, lock contention, stale target
revisions, cycle rejection, and reading a successful edit back through the
service.

Default Linux TUI sessions use a service projection cache from startup and
refresh it after changes reported by the Daemon. Each uncached read scans
the Vault in the daemon and can wait up to the IPC deadline. GUI and
launcher integration remain planned.

## Latest Review

On 2026-11-22, the Linux AArch64 release packaging follow-up verified all
thirteen extracted crates with `cargo package --workspace --exclude
mcbtodo-xtask --locked --allow-dirty --offline` under a fresh
`CARGO_TARGET_DIR`. Cargo used a temporary registry for workspace
dependencies. The reused target directory had reported missing methods
while compiling those dependencies at the same package version. The
release-preparation workflow now enables extracted-crate builds. All
thirteen crates passed the Apache-2.0 metadata and package license check.
The online workspace publication dry-run reached the upload check for all
thirteen crates and skipped each upload.
The repackaged binary archive includes the repository license. It passed
the byte comparison, extracted-binary sandbox smoke, and systemd
user-service timer recovery smoke. The archive
SHA-256 was `99ed8558937421ec39f1591fd13dccb91da37003e2c87d7964e1169c32384d96`.
The workspace check passed 662 tests. GitHub Actions and crates.io
publication for this working tree remain pending.

On 2026-11-22, the Linux AArch64 Agent endpoint editor passed
`cargo xtask check` with 662 tests, zero failures, and zero ignored.
The focused regression covers the 24-column layout, unchanged saves,
cancellation, invalid paths, comment-only external edits, and reload after
the selected Provider disappears. It checks the other endpoint, the default
route, exact revision grants, timeout and output budget after a save.
The real Codex 0.171.0 offline Workflow probe edited the endpoint via a PTY
while the Daemon was running and received the next authorized attempt on the
new endpoint. The existing failure, cancellation, and restart scenarios also
passed. The debug and extracted AArch64 release archives passed sandbox
smoke, and the debug systemd user-service recovery smoke passed. Formatting,
Agent registry and example Vault validation passed. Warning-denied cross
type checks passed for the foreground application and tests on macOS ARM64
and Windows x64 with host pkg-config SQLite. Native runtime checks are pending.
The Linux AArch64 archive SHA-256 was
`4a9518b117e631ac19aa1f60ddfeffda297b149ac096da006cfef258491d46ca`.

On 2026-11-22, the Linux AArch64 default Agent route editor passed
`cargo xtask check` with 661 tests, zero failures, and zero ignored. The
focused test exercises a conflicting external edit, checks that only the
inherited grant switches route, and verifies the exact revision, explicit
provider, endpoint paths, timeout and output budget. Agent registry and
example Vault validation passed. The debug sandbox smoke used the PTY to
switch the default route and verified that preferences and Codex parameters
were preserved. The production Codex 0.171.0 Workflow probe passed with
the offline model fixture. Warning-denied foreground and test cross type
checks passed for macOS ARM64 and Windows x64 with host pkg-config SQLite.
The debug systemd recovery smoke and the sandbox smoke using the extracted
Linux AArch64 release archive passed. The archive SHA-256 was
`d5575563cf994211c09dc51e666cbf1b7c056d3a254a4e4791f16f44add4082b`.
Package verification checked the Apache-2.0 metadata and license files for
all thirteen publishable crates.

On 2026-11-22, the Linux AArch64 Settings slice passed `cargo xtask check`
with 660 tests. A focused test covered unchanged saves, invalid output types,
comment-only conflicts, reload, and policy preservation. The PTY smoke
replaced an invalid `codex.toml` through the editor and verified the saved
fields and unchanged preferences and policy. The real Codex 0.171.0 Workflow
probe passed again with the offline model fixture. Warning-denied macOS ARM64
and Windows x64 cross type checks passed with host pkg-config SQLite.
The Linux systemd user-service smoke also passed checkpoint, restart, and
focus report checks with the debug binaries.

On 2026-11-22, the shared Settings input and SQLite snapshot foreign-key
changes passed `cargo xtask check` on Linux AArch64 with 659 tests, zero
failures, and zero ignored. Focused runs passed 141 TUI tests, 20 backup tests,
and 15 SQLite adapter tests. Removing a referenced artifact from the test
database left `integrity_check` reporting `ok`. The regression first showed
that capture accepted the broken reference. Both capture and restore now reject
it before publication and preserve the database bytes. The backup tests also
passed the version-0 workflow snapshot round trip. Registry and fixture
validation, formatting, diff checks, the three-binary build, and the debug
sandbox smoke with its Settings PTY scenarios passed.

On 2026-11-22, the Keyboard page read-error change passed `cargo xtask check`
on Linux AArch64 with 659 tests, zero failures, and zero ignored. The
regression first reproduced the fallback to Preferences. It now verifies
that Enter cannot save from an unreadable Keyboard page, F5 can recover in
place, and saving the binding returns to the original preferences draft.
Formatting, Agent registry and example Vault validation, the three-binary
build, and the debug sandbox and PTY smoke passed. Warning-denied cross
type checks for the foreground app and its tests passed for macOS ARM64 and
Windows x64 with host pkg-config for SQLite. Native runtime evidence is pending.

On 2026-11-22, the Settings command and Worker capacity cleanup passed
`cargo xtask check` with 658 tests and 140 focused TUI tests on Linux AArch64.
The occupied-Worker regression passed before and after removing the launch-time
check. Workspace checks, example Vault validation, the three-binary build,
sandbox and PTY smoke, and systemd timer recovery passed. The foreground
application and its test code passed warning-denied cross type checks for
macOS ARM64 and Windows x64 using host pkg-config for SQLite.

On 2026-11-22, the Settings page isolation change passed 659 workspace tests
on Linux AArch64 with zero failures and zero ignored. The regression covers
rendering an unreadable preferences file, saving a key binding, opening
Agents, and reloading preferences after file access is restored. Example
Vault validation, Agent registry validation, and sandbox smoke against the
new debug binaries passed. The foreground application and its test code
passed warning-denied cross type checks for macOS ARM64 and Windows x64
using host pkg-config for SQLite. Native runtime validation remains pending.

On 2026-11-22, the Keyboard settings cleanup passed 658 workspace tests on
Linux AArch64. The Unicode binding round trip uses the production snapshot,
publisher, and reader. Agent registry and example Vault validation passed.
The three-binary build and sandbox smoke passed. The PTY now waits for the
Week grid after leaving the Actions menu. `Week` also appears in the menu's
header and could send the next key before Escape was processed.
The foreground application and its tests passed warning-denied type checks
for macOS ARM64 and Windows x64 using host pkg-config for SQLite. The native
jobs are configured in this worktree and still need results for this source.

On 2026-11-22, `cargo xtask check` passed 657 tests on Linux AArch64 with
zero failures and zero ignored. Agent registry validation, the three-binary
build, example Vault validation, and sandbox and PTY smoke passed. The
settings regressions exercise reloading after a conflicting save and
preserving the draft on a read failure. The PTY exercises reloading the
startup repair form and continuing with the corrected timezone. The
foreground application and its tests passed warning-denied macOS ARM64 and
Windows x64 cross type checks using host pkg-config for SQLite.

The production Codex 0.171.0 Workflow probe passed against an offline model
fixture after removing the Worker's metadata precheck. The Codex adapter
test verifies that a capability mismatch does not launch the process.
The host tests verify that revision authorization, deadlines and cancellation
still apply with an adapter that supplies only identity metadata.

On 2026-11-22, shared Agent discovery and the TUI Agents page passed
`cargo xtask check` with 655 tests on Linux AArch64. Agent registry validation,
example Vault validation, sandbox and PTY smoke, and the Codex 0.171.0
offline production Workflow probe passed. The PTY exercised
opening the read-only page from a modified preferences draft, pressing Enter,
returning with Escape, and then saving the draft. The foreground binary
passed warning-denied macOS ARM64 and Windows x64 cross type checks using
the host pkg-config SQLite path. Native runtime and bundled-SQLite builds
still require target toolchains.

On 2026-11-22, the Settings startup cleanup passed `cargo xtask check`
with 655 tests on Linux AArch64. Agent registry validation, example Vault
validation, the three-binary build, and sandbox and PTY smoke passed. The
PTY exercised startup with an obsolete theme override, immediate theme
application, saving under `NO_COLOR`, and changing the startup preference
when the saved view could not be read. An isolated `cargo run --locked`
session also saved `Asia/Shanghai` and the high-contrast theme.

On 2026-11-22, the unified Settings save path passed `cargo xtask check`
with 655 tests on Linux AArch64. The Linux sandbox and PTY smoke and example
Vault validation also passed. A separate isolated `cargo run --locked`
session saved `Asia/Shanghai`, restore-last-view startup, and the
high-contrast theme through Settings.

On 2026-11-22, `cargo xtask check` passed 654 tests on Linux AArch64 with
zero failures and zero ignored. The Agent registry, three-binary build,
sandbox and PTY smoke, and example Vault validation passed. A separate
isolated `cargo run --locked` session saved all three preferences through
Settings.

The Worker now applies the optional host output byte budget to both Agent
adapters. The Unix Agent integration test and the real Codex 0.171.0
offline Workflow probe accepted a result at the exact UTF-8 byte limit and
recorded `outcome_unknown` when the result exceeded the budget by one byte.
Both checks verified no step was committed and the run was stable on restart.
The Unix Agent test also verified that the over-budget Attempt retained its
budget reservation.

On 2026-11-22, the Settings and Agent diagnostics checkpoint passed 652
workspace tests on Linux AArch64 with zero failures and zero ignored.
Formatting, Agent registry, three-binary build, sandbox and PTY smoke, and
example Vault validation also passed. In a separate terminal session,
`cargo run` opened Settings in an isolated home and saved `Asia/Shanghai`,
restore-last-view startup, and the high-contrast theme. The terminal showed
the restart hint for the changed timezone. Focused tests cover view restore
from disk, preference conflicts, unchanged saves, and theme override parsing.

The same review includes the Codex 0.171.0 offline probe. The real app-server
completed initialization, streaming, and cancellation against the model
fixture. The production Workflow probe exercised revision authorization,
approval, disconnect, timeout, crash, cancellation, and Daemon-death recovery.
Online authentication still requires a separate run.

Workspace and test code passed cross-target type checks for macOS ARM64,
Windows MSVC x86_64, and Linux x86_64. The checks used pkg-config SQLite and
treated Rust warnings as errors. Target SQLite linking and native macOS and
Windows runtime verification remain open.

The startup Settings repair passed the workspace Clippy and test gate on Linux
AArch64. The terminal smoke verified that Escape preserves the broken config,
invalid timezone input keeps the form open, and saving the corrected timezone
opens the calendar in that zone. The example Vault passed validation.

The Settings snapshot and Worker Agent checkpoint passed 649 workspace tests
on Linux AArch64 with zero failures and zero ignored. A regression test
reproduced an external comment edit being overwritten by the old save path.
The new save path rejects it and preserves the file. The compact repair test
verifies the explicit replace action at 24×5, cancel, conflict, and successful
replacement. The Worker process test confirms an uncertain result carries only
its fixed status and Attempt identity after cancellation. The three binaries
built, the workspace terminal smoke passed, and the example Vault validated.
The Codex 0.171.0 offline app-server and production Workflow probe passed with
the rebuilt Worker.

The preceding Agent cleanup checkpoint passed 647 workspace tests on Linux
AArch64. Codex 0.171.0 passed the offline app-server exchange and the
production Workflow probe, including revision grants, approval, disconnect,
timeout, crash, cancellation, and Daemon-death recovery. This probe uses an
offline model fixture.

The Keyboard settings checkpoint passed 644 workspace tests on Linux
AArch64 with zero failures and zero ignored. TUI tests cover the visible
focus row at 24×5, cancellation, a duplicate binding, and a conflicting
external edit. The PTY smoke verifies a saved key in the current session
and after restart and checks the other configuration files byte for byte.
Example Vault validation passed.

The grouped Settings checkpoint passed 642 workspace tests on Linux AArch64
with zero failures and zero ignored. A 64×14 render verifies the General and
Appearance headings and reverse focus order. The 24×5 monochrome render
keeps the focused timezone and validation feedback visible after a failed
save. The default Linux workspace smoke verifies both headings through the
terminal entry point, immediate theme changes, startup preferences after
restart, and byte preservation of the three independent configuration files.
`cargo run --locked` opened Settings through the default TUI entry point.
Example Vault validation passed.

The Settings and Worker framing checkpoint passed 639 workspace tests on
Linux AArch64 with zero failures and zero ignored. The PTY smoke verified
the `--timezone` override notice and applied the saved timezone after
restarting without the flag. Example Vault and Agent registry validation
passed. The extracted release binaries passed PTY and sandbox smoke,
systemd restart smoke, and the offline Codex 0.171.0 production Workflow
probe. The same archive check under a shared writable ancestor showed that
a refused Worker installation no longer opens the model connection.
The delivery rollback and schedule-disable tests wait for the fixture lock
when assembling a page. The daemon's independent contention test still
exercises the production poller's nonblocking read and durable cursor.

The Settings and configuration checkpoint passed 637 workspace tests on
Linux AArch64, with zero failures and zero ignored. Empty and partial
`config.toml` files use the shared preference defaults. Invalid values and
unknown keys remain errors. A lone Agent endpoint supplies the default
provider, and the mixed configuration retains its Unix default. Agent
authorization still resolves an exact capability and revision.

`cargo xtask check`, Agent registry validation, example Vault validation,
the three-binary build, and both Linux smoke tasks passed. The terminal
smoke starts with a partial config and verifies defaults, per-field apply
timing, theme changes in the active session, saved startup preferences after
restart, theme preference saves under `NO_COLOR`, and byte preservation of
`agents.toml`, `codex.toml`, and `keymap.toml`. A separate `cargo run` session
also opened Settings and saved a theme in an isolated home. The Rust
cross-target checks covered the applications,
`xtask`, and their test code on macOS ARM64, Windows x86_64 MSVC, and Linux
x86_64 with warnings denied. These were type checks without target SQLite
linking. Native macOS and Windows runtime results are pending. The Cargo
package audit verified the Apache-2.0 metadata and license entry for all
13 publishable packages. The Linux AArch64 release build was packaged and
extracted. The extracted binaries passed the sandbox and systemd restart
smoke tests.

The Settings checkpoint passed 630 workspace tests with zero failures and zero
ignored on Linux AArch64. Example Vault validation, sandbox workspace smoke,
and systemd restart smoke passed. The PTY verifies saving all three settings, applying the theme
by checking a rendered border before restart, restoring the saved view and
timezone on restart, and preserving the bytes of the independent configuration
files. The Agent smoke now uses the same `[providers]` schema as the Worker.
The offline Codex 0.171.0 probe passed both the app-server exchanges and
the production Workflow scenario with Unix and Codex routes. An executable
that exits before answering `initialize` produces no model request and
does not fall back to the other route.
The native macOS ARM64 and Windows x86_64 CI jobs now include Settings
interaction, rendering, and file persistence tests. Their selected suites
passed locally on Linux. Rust cross-target checks passed for those targets and
Linux x86_64, with native macOS and Windows results still pending.

The Codex Worker starts app-server directly. It does not generate or compare a
protocol schema hash or gate the handshake on an exact Codex release. On Linux
AArch64, the available Codex installation passed the offline protocol and
production Workflow probes. The probes exercised structured streaming,
interruption, revision grants, timeouts, cancellation, crash handling, and
Daemon-death recovery. `cargo xtask check` passed 619 workspace tests with
zero failures and zero ignored. The example Vault validated.

The timed calendar recurrence checkpoint passed 615 Linux AArch64 workspace
tests. A rule uses the template zone and preserves elapsed duration,
including when the display zone shows the continuation on another date.
Tests cover both fold choices, gap handling, the explicit offset of the
first instance, and the per-rule projection limit. The Vault rejects a
date anchor mismatch and identifies the source document. The Day and Agenda
test retains the exact occurrence through reload and displays both offsets
when a clock change puts the local end label before the start label.
The example Vault, three binaries, PTY and sandbox smoke, and systemd
restart smoke passed.

The preceding SQLite backup checkpoint passed 610 workspace tests and
17 focused backup tests on Linux AArch64. The CLI stages and publishes
the files. The SQLite adapter captures WAL commits in a standalone
snapshot and validates the expected store without altering its bytes.
Tests reject WAL-mode snapshots without creating sidecars and reject a
wrong store even when the manifest matches. PTY, sandbox, and systemd
restart smoke passed.

The portability checkpoint passed 608 tests on Linux AArch64 and checked
the contents of 13 Cargo packages. The three applications and `xtask`,
including their tests, passed cross-target type checks with warnings treated
as errors for Darwin ARM64, Windows x64 MSVC, and Linux x86_64. Linux-only
operations return an explicit unsupported diagnostic on other platforms.
Native macOS and Windows startup and security behavior still require
native runner evidence.

The desktop notification checkpoint passed 607 Linux AArch64 workspace tests
with zero failures and zero ignored. The Linux `notification_desktop` doctor
check shares the Daemon's session detection and passively checks the current
process `PATH` for an executable `notify-send`. It reports `skipped` without
a configured session, `warning` without an executable helper, and `ok` when
the preflight checks pass. The fixture verifies that no helper is launched,
no session address is disclosed, and no runtime files are created.
Formatting, diff, registry, and example Vault validation passed alongside the
three-binary build, sandbox and PTY smoke, and systemd restart smoke.

The grapheme anchor checkpoint passed 606 Linux AArch64 workspace tests
with zero failures and zero ignored. The test first reproduced lost
position on resize within a long line. The viewport now keeps its
place when widths remove wrapping or heights show the entire preview.
The Proposal regression verified 24×5, 28×5, 88×5, and 24×12 buffers,
return to 24×5, and navigation to the final line. Registry and example
Vault validation, three-binary build, and sandbox and PTY smoke passed.

The review viewport checkpoint passed 605 Linux AArch64 workspace tests
with zero failures and zero ignored. All 122 focused TUI tests passed.
The shared Proposal and Workflow trace viewport restores the visible source
line when the terminal width changes or wrapped mode resumes after vertical
navigation. The mixed-language Proposal regression exercised 24×5 and
70×5 buffers. Formatting, diff, registry, example Vault, three-binary build,
and sandbox and PTY smoke checks passed.

The completion event contention checkpoint passed 604 Linux AArch64
workspace tests with zero failures and zero ignored. Nine Daemon completion
trigger tests and nineteen Vault completion tests passed. The Daemon's event
page reports `Busy` when the Vault writer holds the lock. The background
poller waits one second, retains its durable cursor, and delivers the
completion once after the lock is released. CLI export waits for the lock.
Registry and example Vault validation, the three-binary build, sandbox and
PTY smoke, systemd restart, and the real offline Codex probe also passed.

The Worker Start deadline and Codex installation checkpoint passed 603
Linux AArch64 workspace tests with zero failures and zero ignored. Eight
focused Worker tests passed. Start delivery uses the earliest of the
startup, control transfer, and execution deadlines. Started is durable
before delivery, and unsuccessful delivery records `outcome_unknown`.
Nine `doctor` tests passed. The Linux `agent_codex` check shares the
Worker's configuration validation and executable trust checks. The fixture
verified no model socket connection or runtime files created, and no
instructions disclosed in the report.

Policy and Vault fixture validation, the three-binary build, sandbox and PTY
smoke, systemd restart, and the real offline Codex production Workflow probe
passed. The adapter validates the protocol messages it consumes and does not
depend on a generated schema hash.
All three application entry points and their tests passed warning-free type
checks for Darwin ARM64, Windows x64 MSVC, and Linux x86_64.

The Daemon IPC checkpoint passed 602 Linux AArch64 workspace tests with
zero failures and zero ignored. The twelve focused server tests verify that
the main loop yields on a partial frame, a completed frame gets a response,
and an expired partial Start releases admission without starting the timer.
At this checkpoint the socket thread handled one connection at a time. Only the main
loop dispatches complete commands. The request and response retain separate
one-second transfer deadlines and same-user authorization.

Policy validation, example Vault validation, the three-binary build, sandbox
and PTY smoke, systemd restart smoke, and the offline Codex production
Workflow probe passed. The current adapter has no schema SHA-256 gate.
The three application entry points and their tests also passed warning-free
cross-target type checks for Darwin ARM64, Windows x64 MSVC, and Linux x86_64.
Native runtime evidence for this checkpoint is Linux AArch64.

The sandbox installation checkpoint passed 600 Linux AArch64 workspace
tests with zero failures and zero ignored. `doctor` and production execution
share the Bubblewrap, Bash, and Nushell installation checks. Preflight checks
the fixed paths, file trust, and execution access without launching a tool.
Sandbox smoke separately exercised actual process startup and isolation.

The Worker budget and local transport checkpoint passed 599 Linux AArch64
workspace tests with zero failures and zero ignored. The Worker budget starts
just before the Daemon first attempts to write Start, after Started is durable.
The regression accounts for time spent sending Start. Linux clients and the
Daemon now share the Unix socket peer identity and bounded I/O adapter. The
Daemon retains same-user authorization and distinct one-second request and
response budgets. Registry and example Vault validation, the three-binary
build, sandbox smoke, and systemd restart smoke passed. The real offline Codex
0.171.0 probe passed app-server initialization, interruption, streamed
completion, and production Workflow tests.

The compact TUI checkpoint passed 597 Linux AArch64 workspace tests with
zero failures and zero ignored. Registry and fixture Vault validation,
the three-binary build, and the sandbox smoke passed. The smoke includes
compact PTY interaction and startup with an empty `PATH`. Graph uses the
full width for its list when there is insufficient height for dependency
details. The 96×5 buffer preserves the selected mixed-language title.
At 24×5, Agenda preserves its selected row, mode, feedback, shortcuts,
and Vault warning. Workflow distinguishes an empty queue from an unavailable
queue. Native macOS and Windows CI now request the in-memory renderer and
ScreenModel suites. Both Actions definitions parse after quoting the Windows
MCP test filter as a YAML block. Native runner results are pending.

The recurring calendar and Worker lifecycle checkpoint passed 594 tests
on Linux AArch64 with zero failures and zero ignored. Agent registry and
example Vault validation, the three-binary build, sandbox smoke, and systemd
restart smoke passed.

Month, Week, Day, Agenda, and Timeline now use the same bounded occurrence
query. A date event that begins in the previous month retains its full span
and original occurrence identity. Tests cover 1024/1025 overlaps, sparse
rules with long spans, an actionable error in a 24×5 buffer, and refresh
after a recurring source file changes.

The Linux Worker exit probe signals remaining group members before reaping
the leader and preserves its original status. The new regression first
observed a live descendant after a successful Worker exit. It now verifies
descendant termination, a cached successful exit, and repeat termination.
During startup, the Daemon also checks Worker liveness before publishing
Started. A fixture exits while a descendant holds both protocol pipes.
The next supervisor tick terminates the group, invalidates the claim,
records Failed with zero steps, and releases the slot.
The bounded final-frame drain and Started attempt fencing retain their
existing behavior. The same checkpoint passed the real offline Codex
`0.171.0` app-server and production Workflow probe.

The Week compact checkpoint passed 587 Linux AArch64 workspace tests
with zero failures and zero ignored. At 42×18 the daily counts and focused
preview remain visible. At 24×5 in monochrome the selected date and its
occurrence preview share one line, with Chinese alignment and an intact
right border. Enter opens the same occurrence in Day.

The Linux AArch64 workspace check passed 586 tests with zero failures and
zero ignored. Registry and example Vault validation, three-binary build,
sandbox smoke, and systemd restart smoke also passed. A separate tmux
session in an isolated home launched Month with plain `cargo run`. At
28×6, Space opened Actions, End and Home reached both ends of the menu,
Escape restored the selected date, and `q` exited with status zero.

Month now projects the title, date labels, focus, and busy and deadline
markers before rendering. The footer fits complete shortcut groups by
display width, including remapped Chinese keys. Actions shares the
scrolling viewport used by the view and creation menus. Buffer tests and
the 28×6 smoke check cover the compact layout and menu interaction.

The Workflow Runtime checks for atomic batches and durable cursors before
starting its Vault watcher and completion poller. Daemon assembly has
already bound its endpoint and opened the repository at this point.
Tests reject each missing capability and accept the SQLite repository.

The protocol crate exposes its shared Timer and Notification DTOs on
every target, so `mcbtodo-ports` is a common dependency. The Linux
transport dependency stays target-specific. Rust checks with warnings
denied passed for the applications and their tests on Darwin ARM64,
Windows x64 MSVC, and Linux x86_64 using cross pkg-config for SQLite.
Native CI now requests application test builds on macOS and Windows.
Native linking, execution, and platform-specific security are still
awaiting evidence on those two systems.

The Linux AArch64 Codex offline probe passed real app-server initialization,
thread start, interruption, and streamed completion. The production Workflow
probe passed configuration, protocol capability checks, revision grants,
approval, disconnect, timeout, crash, cancellation, and Daemon-death
recovery. No generated schema hash is part of the current acceptance gate.

The Daemon's wake calculation includes the deadlines for Worker startup,
execution, cancellation grace, and final-frame drain. The regression first
observed a 50 ms sleep at an elapsed startup deadline. It now verifies
immediate wake at deadlines and normal polling during the cancellation grace
period. The Agent and Script paths share this calculation. Attempt fencing,
budget reservation, and result commits retain their existing transactions.

Proposal details and Workflow traces share the `PannableReview` viewport.
It wraps by default and retains the first visible source line when toggling
to unwrapped inspection. In-memory 24×5 tests check mixed Chinese and Latin
text, borders, and navigation through the production key handlers. The
583-test Linux AArch64 workspace checkpoint passed with zero failures and
zero ignored. Example Vault and Agent registry validation passed. Workspace
smoke exercises a real 28×6 pseudoterminal with `NO_COLOR=1` and an empty
`PATH`. It checks Help at the start and end, sends Home and Escape, and
verifies that Month returns to the selected date. The supervised Worker
checkpoint also passed the systemd restart smoke and the offline Codex
`0.171.0` production probe.

The Daemon uses `NotificationStore` for Inbox, reminder scanning, and
desktop-delivery persistence, and `FocusSessionStore` for timer checkpoints
and reports. Daemon assembly supplies the Timer and Workflow Runtime with
separate SQLite connections while retaining a shared transaction boundary
for operations in the workflow repository. IPC re-exports the existing
notification and timer DTO names. JSON fixtures pin the notification wire
shapes. An in-memory focus store verifies that a failed Pause leaves the
timer running and that retry includes the elapsed interval.

Reminder delivery retains a popup acknowledgement in memory when saving the
result fails. The next poll retries the acknowledgement before claiming any
new work. Restart recovery marks interrupted deliveries with exhausted
budgets as failed and keeps the Inbox entry available. The SQLite schema is
unchanged. The Linux AArch64 reminder checkpoint passed 580 workspace tests
with zero failures and zero ignored, Agent registry and sample Vault
validation, sandbox smoke, and systemd restart smoke. The preceding
578-test focus checkpoint also passed the real offline Codex production probe.

The Daemon uses `WorkflowProgressStore` for host transitions, step appends
and operator resolution records, and `ScriptAuthorizationStore` for exact
revision and node grants. A two-connection SQLite regression reproduced a
host step append consuming an active Worker step. The immediate writer
transaction now rejects this append and host terminal transitions while an
Attempt is active. It permits same-node cancellation and still accepts the
fenced Worker result. The schema stayed at version 1. The workspace check
passed 576 tests and the sample Vault, sandbox smoke, systemd restart smoke
and Codex 0.171.0 offline workflow probe passed.

Workflow approval now binds the decision to the UUID, revision, waiting node,
step count and exact stored review text. The Daemon recomputes the pending
review and rejects missing or stale identifiers. SQLite compares the loaded
revision and detail when committing the step. The regression uses separate
connections to prove that an intervening refresh prevents a stale append.
The TUI confirmation projects the reviewed snapshot and configured key hints.
In a 24×5 monochrome terminal the remapped `y` still scrolls and a fresh
`Enter` submits. With the default keymap a fresh `y` submits.
CLI automation must retain `approval_review` alongside the `detail` it shows
to operators and pass the identifier with `--review`. Upgrade the client
and Daemon together. The step history schema and rejection request are
compatible with existing data and clients respectively.

The Daemon reads traversal history, step metadata and bounded artifact chunks
through `WorkflowHistoryStore`. The SQLite contract test reopens the database,
decodes an existing JSON trace, resumes an artifact at its returned byte
offset, and rejects invalid stored traces. The Daemon exercises the existing
step and artifact response shapes through its command path.

The Daemon uses `WorkflowRunCatalog` for lookup, reverse-insertion-order
pagination and manual enqueue. SQLite binds the run UUID in one write
transaction and returns the persisted row. The host validates publication
and distinguishes matching retries from collisions. Two SQLite connections
submitting different parameters for the same UUID observed the same winning
binding. Reopening the database found a single pending run.

The Daemon registers, inspects, and disables rules through
`WorkflowScheduleStore`. Registration retains atomic installation of the
schedule and its trigger rule. Disabling now reads the schedule by UUID
inside the writer transaction. A two-connection regression reproduced the old
path overwriting a missed-occurrence count and verifies preservation across
disable, repeat disable, and restart. Schedule summaries now belong to
`mcbtodo-workflow`. The IPC re-export and a JSON fixture preserve the stored
and wire shapes.

On 2026-11-22, all seven priority ports had production callers. The stable
interfaces cover Agent requests, local transport, Worker process control,
script sandboxing, Workflow Attempt persistence, completion-event reads, and
desktop notifications. The Worker applies the exact capability and revision
grant and caps the deadline before the Unix provider executes. A recording
provider test exercises this authorization boundary independently of socket
traffic. `worker_release_fences_start_and_preserves_uncertainty_with_a_substitute_store`
verifies that Started is persisted before Start is sent, an unsuccessful
durable write sends no Start bytes, and a failed pipe write records an
uncertain outcome without a second write from `BufWriter::drop`. CLI and
Worker clients now share the Linux `LocalTransport` connector. The CLI
rejects an unexpected peer UID before framing the request.

Daemon workflow and focus connections moved to `mcbtodo-storage-sqlite`.
The workflow adapter initializes an empty database at version 1 and rejects
nonempty version 0 databases, including on restore. Tests verify preservation
of history, notifications, and cursors and rejection of unknown schema versions.
The completion journal now uses the same SQLite adapter crate. Vault still
owns the writer lock and decides completion recovery from the old and new
Markdown digests. The database path, schema and recovery protocol are
unchanged. The Vault package depends on `rusqlite` only in tests that
construct fixtures and verify persisted state.
The completion poller reads source facts through `CompletionEventStore` and
consumes pages through `CompletionDeliveryStore`. Its substitute-store test
verifies that a failed commit backs off and resumes from the durable cursor.
The SQLite regression verifies rollback of the run, receipt and cursor, then
deduplication after reopening the store. The production adapter retains its
existing transaction and schema.

Clock trigger definitions and validation now live in `mcbtodo-workflow`.
Daemon registration and SQLite delivery compile the same trigger. The IPC
module re-exports the original type names and a fixture checks the stored
Cron/fold and replay policy JSON. Tests cover the replay bounds, input
length and timezone validation, the DST fold, and restart delivery for
interval and Cron rules. The SQLite schema and delivery transaction stayed
the same.

The Daemon uses `WorkflowQueueStore` for wake timing and clock delivery.
The SQLite adapter selects the next wake in a coherent read snapshot and
keeps clock rules eligible while the Worker slot is occupied. Reading a due
run grants no execution rights. Occurrence inserts, counters and the rule
cursor share the existing transaction. A regression fails the second insert,
checks rollback, then reopens SQLite and verifies exact replay of the due
occurrences and deduplication on the next tick. Run summary types now belong
to `mcbtodo-workflow`. The protocol re-exports them with the same wire shapes.
The Linux AArch64 queue checkpoint passed 566 workspace tests with zero
failures and zero ignored, example Vault validation, sandbox and systemd
smoke, and both real offline Codex probes with Codex `0.171.0`. Thirteen
publishable packages passed archive creation and Apache-2.0 verification.
The macOS ARM64, Windows x64 and Linux x86_64 cross-checks type-checked
Rust tests with warnings denied and pkg-config SQLite.

The TUI view selector uses one scrollable row per view and displays its
configured direct key. The 24×5 monochrome regression scrolls through all
nine views, checks the current-view marker and returns to the main menu on
Escape. The Linux AArch64 checkpoint passed 564 workspace tests with zero
failures and zero ignored. The example Vault, sandbox smoke, and Apache-2.0
archive checks for all thirteen publishable crates also passed.

The Linux AArch64 clock-rule slice passed 563 workspace tests with zero
failures and zero ignored. Agent registry validation, example Vault
validation, sandbox and systemd smoke, and the real Codex 0.171.0 offline
probe passed. All thirteen publishable packages passed dirty-tree
`cargo package --no-verify` and archive license checks.

The Linux AArch64 offline Codex probe verified the app-server handshake and
restrictive ephemeral `thread/start` settings through the protocol messages
the adapter consumes. It also started a turn and correlated its interruption
response with the terminal `interrupted` notification. An isolated loopback
Responses fixture verified streamed Chinese text and typed result decoding
with the real app-server. The Worker selects its configured provider
after exact capability and revision authorization. The optional Workflow probe configures
`provider = "codex"` and exercises the production CLI, Daemon and Worker in a
temporary home against a same-user Unix model fixture. It verifies revision
and malformed configuration rejection before connection, unsupported
configuration rejection before model traffic, and approval before downstream
execution.
Model disconnect, stalled response, app-server SIGKILL, Workflow cancellation
and Daemon SIGKILL each leave a durable uncertain run. The probe observes
connection closure and exit of the sampled process tree after Daemon death.
It also verifies late-result fencing and same-ID resubmission without replay.
The Worker reports observed Agent uncertainty using a fixed, attempt-bound
status. The Codex probe verifies that disconnect and app-server SIGKILL
leave an Agent diagnostic and zero steps, including after restart. The
status carries no Provider error text. The Daemon retains its reservation
and continues to own the durable outcome.
The Worker fences results returned after the deadline or cancellation. The
adapter bounds frame size, cumulative response bytes, stream messages, and
assistant text.

The Worker routes both the Unix socket and Codex implementations through the
exact route resolved by `AgentPolicy`. Policy tests reject duplicate grants,
unsafe endpoints, and unconfigured providers. The selected adapter checks its
execution prerequisites. Policy,
revision authorization, budget, deadline, cancellation, idempotency, and final
result submission remain host-owned.

Linux `doctor --json` reports whether `agents.toml` is absent, usable, or
rejected and identifies the selected backend for a usable policy. The
Worker and doctor use the same bounded, no-follow policy loader.
The Unix and Codex adapters report `Unchecked` health before actual
dispatch. Tests cover private path validation, malformed
and oversized policy, diagnostics without policy contents, and inspection
without any connection to the configured endpoint. The 554-test Linux
AArch64 workspace check, sandbox smoke, and real offline Codex probe passed
with these changes.

The Linux AArch64 workspace check passed with 553 tests, zero failures and
zero ignored after the Outline and Inbox presentation changes. Agent registry
validation, example Vault validation and the sandbox smoke passed for both.
The completion origin attribution slice passed separately with 548 tests.
The preceding 544-test workspace check and sandbox smoke passed after the
Agent outcome protocol change. The Codex `0.171.0` probe also passed with
the three workspace executables.
The first-run smoke rendered Month and exited on `q` with an empty `PATH`.
Live upstream authentication, managed distribution, shared resource
scheduling, and the public plugin protocol remain pending.

The Workflow repository commits the Agent budget reservation, run transition
and Attempt claim together. A forced Attempt insert failure rolls back the
budget and run state. The test verifies no Worker activation and one claim
after reopening SQLite. A separate production Worker regression induces a
sandbox setup failure before script release and verifies a failed step with
its diagnostic, no artifact, Worker reaping and the same trace after
reopening SQLite. A release or post-release infrastructure failure with
uncertain execution still takes the `outcome_unknown` path.

The Daemon moves Prepare writes and Ready waits to a background thread.
Process ownership and Started, Start, and result submission remain in the
Daemon loop. A stalled-child regression checks that the runtime tick returns
quickly, the slot is reaped on expiry, and queued work proceeds. An additional
test cancels the run during the handshake and verifies that reopening the
database does not replay the cancelled Attempt. The packaged sandbox smoke
uses the CLI to start and pause the timer while the Worker holds back its
Ready message. It then sends malformed Ready and observes a failed run with
no committed steps and a reaped Worker. Process launch, reaping, and the
short bounded Start write remain synchronous.

After reaping a Worker, the Daemon polls for the final protocol frame over a
bounded 100 ms window and keeps the execution slot occupied. The main loop
can service requests while the reader catches up. The Daemon tests verify
delivery across ticks, expiry and cancellation fencing, and durable outcomes
after reopening SQLite.

`vault completion-events --after 0` exports bounded JSON Lines pages of
committed events with a local sequence and the pre-completion Markdown
digest. The regression verifies cursor resume, rejection of negative cursors,
and exact SHA-256 output. The existing bare event output retains its shape.
New CLI completions and applied completion proposals record the installation
UUID in the pending row. The Linux AArch64 tests verify first-use races,
export from another home, historical version 1 rejection, origin validation,
recovery, a byte-exact backup and restoration to a new identity. Logical
export with `--logical` uses that same bounded page and projects the facts
into a `mcbtodo.completion-event/v1` envelope. The CLI test checks the full
envelope against the original event, cross-home stability, and rejection
without a cursor. Manual logical import uses the existing intent protocol
and a durable UUID index. The CLI regression verifies partial-file retry,
identity conflicts and export from a second home. Vault regressions verify
rejection of journal versions 1 and 2, version 3 reopening, recovery before and after Markdown
publication, stale revisions and preservation of local evidence. The
Daemon regression verifies that a matching rule fires only for the local
completion when both a historical import and a local completion are
present. Device authentication, transport and merging divergent edits
remain planned.

The TUI projects a `ScreenModel` before drawing. Shortcut presentation is now
also projected from the loaded `Keymap`, so the main footer, view menu, help
overlay, and Workflow footer use the same configured keys as input handling.
The creation-menu projection uses the shared scroll viewport. A 24×5
rendering regression exercises scrolling to the last action, the right border,
returning to the previous menu, and opening the time-block picker.
The regression covers custom movement, menu, help, reload, quit, picker and
view bindings. The new tests verify narrow
and short Month layouts, Chinese and Latin column alignment, and
high-contrast help and error placement. The 27×5 no-color Agenda case checks
Chinese column alignment and the placement of the mode, border and contextual
footer. Week presentation now supplies rendered cell labels, compact
summary counts and a focused occurrence preview from `WeekScreenModel`.
The in-memory fixture verifies the start, continuation and preview of a
mixed-language overnight event. Existing buffer and navigation tests cover
wide and narrow Week layouts and opening the same occurrence in Day view.
The creation form projects its labels, values, focus and primary action
without accessing Vault in the renderer. Two in-memory rendering regressions
cover a focused date and footer in a six-row monochrome terminal and the
cursor after a long mixed Chinese and English title in high contrast.
`WorkflowScreenModel` projects the run list, details, timezone, trace title
and footer. In-memory tests exercise a 30×6 high-contrast mixed-language
view and check that a run with zero steps has no trace shortcut. Deadline
and time-block regressions check the focused input and dismissal in 28×5.
The shared picker keeps Chinese document and WorkUnit matches visible at
that size. A 28×4 monochrome fixture checks the active time, focus modifier,
validation message, and dismissal. Existing time-block tests cover DST and
stale revision fencing.
Outline checks cover a blocked WorkUnit in 23×5 monochrome, source selection,
mixed-language alignment, and an in-memory high-contrast hierarchy and empty
state. Inbox checks cover a title-first row and its right border in 24×5,
project picker focus and dismissal, assignment using the observed revision,
and footers that reflect the actions available in empty lists.
Day and Agenda now project focus and the renderer uses projected menu and
footer data. The 24×5 timer menu keeps Escape and supported shortcuts visible
while preserving the calendar row and its border.
An end-to-end smoke failure exposed
that raw transcript searches missed text split by Ratatui cursor updates.
The smoke now evaluates the rendered PTY screen through `vt100`, and the
Linux AArch64 sandbox smoke passed after that change. The visual stage still
needs broader fixtures and more extraction of view formatting.

On 2026-11-22, the application suite gained
`serialized_vault_calendar_projects_business_objects_across_display_zones`.
It loads serialized Project, Task (including a dated deadline), WorkUnit,
all-day event, and zoned event Markdown through `Vault::load`, then checks
owned calendar projections and stable dates for all-day events and date-only
deadlines. The Tokyo event and timed deadline appear on November 25 in Shanghai
and November 24 in Los Angeles, with the deadline's UTC instant preserved.
`serialized_calendar_preserves_the_dst_fold_and_rejects_a_gap_endpoint`
projects a New York event across the repeated hour with both offsets and a
20-minute elapsed duration. Its spring-forward fixture fails validation with
the source document and timezone in the diagnostic. Recurring exact-time
calendar rules across transitions remain outside this acceptance.

Review performed on 2026-11-22 against the visible GitHub Actions history and
the current local worktree. The hosted Linux CI failures include two distinct
causes: `sha2` 0.11.1 no longer formats its digest with `LowerHex`, and Linux
Worker tests failed to observe sandbox startup under the existing test
environment and timing. The local changes encode digests with `hex::encode`,
and start the Agent budget after the Worker Start handshake. Linux CI installs
Bubblewrap because workspace tests and packaged smoke execute scripts in the
Linux namespace sandbox; it installs Nushell because the supported Nushell
runner has an integration test. These are CI test prerequisites, not
application runtime dependencies or instructions to install them for TUI use.
The optional `cargo xtask smoke-systemd` now runs directly in Rust. On Linux
AArch64 the built `xtask` passed with a PATH containing only Bubblewrap and
the systemd tools. It verified recovery of the same session and the checkpoint
duration after a forced service restart, plus both report formats. The fixes
still require a hosted Linux CI rerun.

On 2026-11-22, the default TUI startup path was changed to initialize the
standard workspace only when no explicit `--vault` is supplied. This lets a
new user run `cargo run` without first invoking `mcbtodo init`, while preserving
existing configuration and avoiding hidden initialization for external Vault
use. The two focused CLI tests passed, and an interactive PTY run with a
temporary `HOME` rendered the Month view and exited cleanly on `q`. The full
`cargo xtask check`, Agent registry validation, example Vault validation, and
Linux sandbox smoke also passed on this worktree. The test suite verifies
layout creation and external-Vault isolation; a real clean-home graphical
session and ongoing daily-use reliability remain outside this check.

On 2026-11-22, `cargo check --locked --tests` passed on the Linux AArch64
host for `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, and
`x86_64-unknown-linux-gnu`, with Rust warnings denied and no Cargo manifest
warnings. The checked packages were `mcbtodo-domain`, `mcbtodo-ports`,
`mcbtodo-agent-codex`, `mcbtodo-platform`, `mcbtodo-protocol`,
`mcbtodo-execution`, and `mcbtodo-worker`. Worker protocol process tests
remain Linux-scoped because they start the real Linux executor. On macOS
and Windows the cross-check includes the unsupported Worker entry point,
with Codex and execution modules gated out. CI now has a job to repeat the
macOS and Windows checks. Hosted results for this change and native
macOS/Windows runtime behavior remain pending.

On 2026-11-22, a fresh local `cargo check --locked --tests` with
`RUSTFLAGS='-D warnings'` also passed for `aarch64-apple-darwin`,
`x86_64-pc-windows-msvc`, and `x86_64-unknown-linux-gnu` for the three
executables, Vault, SQLite, Workflow, and Protocol. This used
`LIBSQLITE3_SYS_USE_PKG_CONFIG=1` and `PKG_CONFIG_ALLOW_CROSS=1` to type-check
against the available pkg-config SQLite path. Bundled-SQLite cross checks
stopped at the C toolchain step. Native launch, terminal behavior, file
locking, process supervision, and sandbox guarantees still require target
runtime evidence.

On 2026-11-22, `cargo xtask check` exited successfully, the example Vault
validated, all thirteen publishable crates passed `cargo xtask verify-crate-packages`
and dirty-tree package creation, and an extracted native AArch64 release
archive passed the sandbox smoke. The first packaged smoke attempt failed when
the Worker-crash recovery scenario tried to restart the Daemon and received
`mcbtodo-daemon already holds the state directory lock`; an immediate complete
rerun passed. Review then found that the smoke helper accepted a successful CLI
socket request as proof that its newly spawned Daemon was ready, even if that
child had exited and another listener answered. The helper now also verifies
that the spawned child remains alive after the readiness request. The packaged
sandbox smoke passed after this change. This closes that false-readiness path,
and the Daemon now retries the state lock for up to 250 ms on the same file
descriptor. Old-socket inspection starts only after lock acquisition.
Tests cover a lock retained by a duplicate descriptor, a live endpoint that
must remain untouched, and explicit unlock on normal drop. The latest local
workspace and restart smoke checks passed. The owner of the lock in the
earlier failure remains unconfirmed. The latest visible successful GitHub runs are
Dependabot checks for commit `cbd4928`, not this dirty local worktree, so they
do not validate these changes.

The extracted-package smoke now also launches the packaged Daemon against a
development-only `xtask` Worker fixture. The fixture completes the real
Prepare/Ready/Start exchange and then emits an invalid protocol frame. The
smoke requires `outcome_unknown`, zero step traces, and termination/reaping of
the Worker process. This adds coverage for the packaged Daemon's post-start
protocol-failure path without adding fault-injection behavior to the shipped
Worker. It does not establish that the packaged Worker itself emits malformed
output, nor does it cover combined process faults or external-side-effect
reconciliation. The Linux smoke also runs the packaged Worker until its script
publishes a deterministic marker, kills that Worker, and verifies the marker
persists, the run remains `outcome_unknown` with no committed step, and
reopening the Daemon does not replay the attempt. This is a simulated
side-effect boundary, not reconciliation of a real external system. On
2026-11-22, `cargo xtask smoke --bin-dir target/debug --sandbox` passed with
both scenarios included.

The reminder path constraint now belongs at workspace-aware adapters: CLI and
TUI validate the active Vault through `WorkspacePaths`, and proposal apply
revalidates before publication. `mcbtodo-application` no longer resolves
home-relative paths to enforce an operating-system layout rule. This preserves
the dependency direction and keeps the default-Vault policy out of the
business-use-case API.

The Agent deadline supervisor also preserves the budget-exceeded diagnosis
when cancellation cannot be delivered to a Worker that has already exited;
the run remains `outcome_unknown`, and the transport error is retained as
additional detail. The deadline regression passed five isolated runs before
this branch correction, and the full workspace check passed after it.
The Worker protocol expresses timeouts in whole seconds while Daemon Agent
budgets retain millisecond precision. The Daemon now rounds the Worker timeout
up, so the Worker cannot independently time out before the Daemon's precise
budget deadline; the Daemon remains responsible for enforcing that deadline.
After this correction, `cargo xtask check` passed with all 69 Daemon tests,
including the new rounding boundary test; the example Vault validation, Agent
registry validation, and sandbox workspace smoke also passed locally.

On 2026-11-21, GitHub Actions run `44909569523` failed during workspace tests
on both Linux architectures. ARM64 had two failing production Worker tests;
x86_64 had those same two plus the Agent deadline test. The job installed
Bubblewrap and Nushell only after `cargo xtask check`, so the script tests
could reach sandbox startup without the declared Bubblewrap environment and
failed before observing a workload. The x86_64 Agent test also exposed a
deadline race: its execution budget began before Worker startup and the
Ready/Start handshake, so startup time could consume the Agent's execution
allowance. CI and
release-preparation now install sandbox dependencies before workspace checks.
The Daemon now starts the Agent execution deadline only after Start is
successfully delivered. After that change, `cargo xtask check`, example Vault
validation, `cargo xtask smoke --bin-dir target/debug --sandbox`, and
`cargo package --workspace --exclude mcbtodo-xtask --locked --no-verify
--allow-dirty` passed locally. A new GitHub-hosted run on both architectures
is still required; local passes do not establish hosted-runner behavior.

The related Dependabot runs on 2026-11-21 were also inspected. The `sha2`
0.11.1 update independently failed to compile because its digest output no
longer implements `LowerHex`; the workspace now uses `hex::encode`. The
`serde-saphyr` 2.2.0, `rusqlite` 0.43.0, `actions/checkout` 7.0.1, and
`actions/upload-artifact` 7.0.2 runs failed in the same workspace-check step
on the Worker startup/cancellation tests, so those runs do not establish
dependency-specific regressions. In that November 21 review, the full
`cargo xtask check` passed, and the daemon's 68-test target passed three
consecutive runs. Agent registry validation, example Vault validation,
sandbox smoke, package/license verification, and `git diff --check` also
passed. These local results do not replace a hosted rerun.

The repository governance audit found missing ownership, issue-intake, and
security-policy files. `.github/CODEOWNERS`, a structured non-security bug
form, and `SECURITY.md` have since been added and indexed. The live GitHub
repository currently has private vulnerability reporting disabled and no
branch protection on `main`; those remote settings require maintainer action.
Consequently the policy explicitly does not claim an operational private
disclosure channel, and CODEOWNERS review requests are not enforced as
required approvals until branch rules are configured.

On 2026-11-21, `cargo xtask verify-crate-packages` was added to Linux CI and
release preparation. It reads publishable workspace members from Cargo
metadata, requires the `mcbtodo` package naming convention, `Apache-2.0`
metadata, then checks each Cargo package listing for a `LICENSE` archive
entry. This automates the license-presence gate only;
package-content, third-party notice, repository metadata, and provenance
reviews remain required. The new command was locally validated on the complete
workspace; no GitHub-hosted workflow run is claimed.

On 2026-11-21, verification ran `cargo fmt --all -- --check`,
`cargo xtask agent validate`, `cargo xtask check`,
`cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai
validate`, and `cargo xtask smoke --bin-dir target/debug --sandbox`; all
passed. A freshly built AArch64 release archive was extracted to a temporary
directory and its binaries passed `cargo xtask smoke --bin-dir
<extracted>/usr/bin --sandbox`, including the packaged Worker nonzero-exit
case. The workspace check includes the focused Linux production-cancellation
regression and the full workspace tests, Clippy, and doctests. The sandbox smoke
also verifies sampled Worker descendants exit after forced Daemon termination.
This confirms
the registered harness/workflow context, workspace checks, and fixture/sandbox
validation for this checkout. It does not close the remaining independently
supervised Worker failure-acceptance gaps in M5 or establish third-party
provenance compatibility or release authorization. The malformed-readiness
smoke runs the supplied Daemon binary with a fault-injection Worker substitute
and verifies fail-closed handling, zero step commits, and Worker reaping; it
does not test malformed output emitted by the packaged Worker binary. A
separate smoke sends malformed Prepare input to the packaged Worker and
requires rejection before readiness. Combined packaged-Worker fault cases
remain unverified.

On 2026-11-21, the Worker process integration test and `cargo xtask smoke`
also send a malformed Prepare frame directly to the Worker executable selected
from the target or extracted release directory. Both require a nonzero exit
and no readiness bytes on stdout. This covers the actual Worker binary's
rejection of malformed supervisor input. It does not make the Worker emit
malformed output, test Daemon supervision of a faulty packaged Worker, or
cover combined process faults.

## Milestones

| Milestone | Status | Evidence | Remaining acceptance gap |
| --- | --- | --- | --- |
| M0: domain and temporal rules | Partial | `crates/domain/src/{time,recurrence,graph}.rs`; CLI and MCP share `time::parse_date`. Application tests load serialized Markdown and verify deadlines, daily and weekly calendar projection, DST rules, cross-zone overlap, and elapsed duration. Day and Agenda tests verify focus and explicit offsets during a fold. | RFC 5545 recurring-event import and full timed-event navigation across all calendar views remain open. |
| M1: Markdown Vault and CLI | Partial | `crates/vault/src/{lib.rs,persistence.rs,watch.rs}`; `crates/application/src/lib.rs`; `apps/mcbtodo/tests/cli.rs`; `crates/tui/src/tui/watch_tests.rs` | Loading, validation, atomic writes, CLI commands, and shared debounced Vault watching for TUI and daemon exist. The daemon retains its last valid Vault snapshot, derives owned reminder definitions from it, and rejects invalid external edits without discarding either snapshot or reminder definitions. Project creation, Task/Inbox capture, deadline updates, time-block/reminder creation, WorkUnit creation/completion, workflow binding, Inbox-to-Task conversion, revision-checked recurring Task materialization, and atomic iCalendar event import use application commands. Inbox conversion publishes a deterministic Task before marking the retained Inbox source; retries verify exact content and reject conflicting edits. Focus report metadata is now read from one application snapshot. The Linux default-Vault TUI uses the IPC projections described above. Other reads still load Markdown directly. A general daemon query index remains open. |
| M2: daemon, IPC, and time engine | Partial | `apps/mcbtodo-daemon/src/`; `crates/protocol/src/`; systemd deployment and smoke task | Focus persistence/recovery, notifications, bounded completion event reads, IPC, and daemon-owned Vault change validation exist. Focused coverage verifies valid external changes replace the cached snapshot and invalid Markdown preserves the last valid snapshot. Workflow Task creation obtains its Project revision through the shared application query and writes through the shared application command; Vault rechecks that token under the writer lock. Reminder Inbox publication and desktop delivery use a durable outbox with bounded exponential retry and restart recovery; delivery is at-least-once across a crash after the helper side effect, and occurrences older than the 24-hour scan horizon are intentionally not backfilled. Extended-running and multi-session delivery acceptance remains open. The completion poller's direct Vault event reads are storage-facing infrastructure, not unshared business writes. |
| M3: calendar-first TUI | Partial | `crates/tui/src/tui/`; `crates/platform/tests/workspace_paths.rs`; calendar, Inbox triage, and interaction tests | Calendar projection, key-driven creation, Inbox-to-Task conversion, graph/timeline views, and configurable Month/restore-last-view startup exist. Config validation covers the policy; private state storage tests cover bounded atomic writes, path confinement, symlink rejection, ownership and permissions. `views_menu_covers_calendar_and_planning_views_without_losing_date_cursor` exercises all nine `Space u` menu destinations and asserts the date cursor is retained; `week_continuation_hour_opens_the_same_multiday_occurrence_in_day_view` verifies a multi-day timed occurrence remains focused when opened from its continuation hour; `agenda_focus_preserves_a_multiday_all_day_occurrence_from_a_continuation_day` verifies a multi-day all-day occurrence remains focused from a non-start day through Day view and Vault reload; `recurring_occurrence_focus_survives_month_and_week_intermediates_for_multiday_agenda` verifies exact recurring-occurrence restoration through Month and Week while retaining the selected Agenda day; `calendar_views_preserve_recurring_focus_across_every_direct_transition` exercises all 16 directed transitions among Month, Week, Day, and Agenda with a three-day recurring all-day event, asserting occurrence focus and date range; `month_selection_creates_an_inclusive_all_day_event_across_month_boundary` verifies selecting November 30 through December 1, creating an event, reloading the Vault, and excluding December 2. Saved-view names are allowlisted. Full calendar interaction acceptance and an interactive end-user session remain unverified, including timed multi-day events, timezone boundaries, and narrow-terminal rendering. |
| M4: task graph and workflow compiler | Partial | `crates/domain/src/graph.rs`; `crates/workflow/src/`; `crates/tui/src/tui/{graph.rs,render.rs,calendar_tests.rs}`; `xtask/src/smoke.rs` | DAG validation, typed compilation, publication, and simulation exist. The Linux sandbox smoke exercises a four-node Graph Diff and a published workflow end to end. On the local route, the TUI caches its Graph projection for the lifetime of the validated Vault snapshot and invalidates it on snapshot installation. List rows are built only for the visible terminal window. `graph_projection_cache_refreshes_with_the_validated_vault_snapshot` covers invalidation after a document change. This removes repeated full-projection construction during navigation/redraw and full-list text allocation, but large-Vault latency, memory use, and graph editing behavior remain unmeasured. |
| M5: durable scheduler and script runner | Partial | `crates/storage-sqlite/src/run_store.rs`; `apps/mcbtodo-daemon/src/runtime.rs`; `apps/mcbtodo-daemon/src/runtime_tests.rs::{daemon_supervises_worker_process_and_persists_its_result,worker_spawn_failure_fails_the_claimed_run_and_invalidates_its_attempt,malformed_worker_readiness_frame_fails_closed_in_production_supervisor,mismatched_worker_result_after_start_becomes_unknown_without_replay,terminating_worker_kills_its_process_group_and_reaps_the_worker,cancelling_running_script_through_daemon_reaps_worker_and_records_unknown,worker_crash_after_start_becomes_unknown_and_is_not_replayed_after_runtime_restart,result_commit_failure_becomes_unknown_without_replay_after_restart}`; `crates/platform/src/process.rs`; `apps/mcbtodo-worker/tests/process_protocol.rs`; RunStore attempt tests; `apps/mcbtodo/src/workflow_runtime_cli.rs`; `crates/workflow/src/schedule.rs`; `xtask/src/smoke.rs`; Worker v2 contract in `docs/design.md` §11.3 | Durable scheduling, recovery, authorization, sandbox execution, and one-time operator resolution of `outcome_unknown` runs exist. The production Daemon starts one `mcbtodo-worker` process for script/Agent attempts, sends revision-bound source bytes, persists Started before Start, checks returned attempt identity, waits for successful child exit, and commits results through the Daemon-owned RunStore transaction. Process startup failures invalidate the claimed attempt and fail the current run; focused regressions cover process-spawn failure and a malformed readiness frame through the production supervisor, with no step commit. The mismatched Result regression emits a valid but mismatched frame from a fixture subprocess, passes it through the production `read_worker_messages` decoder and Started `poll_worker` path, then verifies process-group termination/reap, `outcome_unknown`, no step commit, and no replay after reopening the RunStore. A freshly extracted release archive now passes a sandbox smoke where an `exit 23` script is run through its packaged Worker; the Daemon persists one failed step and a trace reason containing the exit status. Separately, smoke sends malformed Prepare input to the packaged Worker and requires rejection before readiness. A development-only fixture also makes the packaged Daemon reject malformed post-Start Worker output. These tests verify Daemon protocol supervision but do not establish that the packaged Worker emits malformed output or cover combined process/protocol faults. Linux coverage exercises production Daemon cancellation of a live sandbox script and SIGKILL of a Worker after Started. Worker startup arms a Linux parent-death signal and validates the expected Daemon PID; the sandbox smoke force-kills the Daemon after a script side effect and verifies sampled Worker descendants exit, then verifies restart recovery to `outcome_unknown` without replay. A separate packaged-Worker smoke writes a deterministic output marker, kills the Worker, and verifies marker persistence, no committed step, and no replay after Daemon restart; this is a simulated side effect, not external-system reconciliation. This process cleanup does not undo or determine the outcome of real external side effects. Non-ESRCH process-group kill errors are surfaced. The store persists monotonic epochs and exact run/revision/node/step binding, and restart invalidates unresolved attempts. A database epoch is not an expiring Worker lease and cannot undo external effects. M5 remains partial: packaged-Worker outbound protocol/fault combinations and external side-effect reconciliation are not accepted; reconciliation remains integration-specific. Result transaction failure and no replay, uncertain outcomes, and interruption state recovery have focused coverage. Distributed Worker clusters remain deferred. |
| M6: MCP and AI operations | Partial | `apps/mcbtodo/src/mcp/`; `proposal.rs`; `crates/platform/src/agent_policy.rs`; `crates/ports/src/{lib.rs,transport.rs}`; `crates/execution/src/agent.rs`; `crates/application/src/lib.rs`; `xtask/src/smoke.rs`; representative adapter matrix below | Typed tools, Vault-bound proposal approval, revisions, policy parsing, the business-shaped `AgentProvider` port, the shared host Worker-capacity admission path, and the production AgentPolicy routing path exist. Unix socket, Codex, and stdio Agent plugin adapters are selected by explicit capability/revision grants, and the selected adapter retains host-side policy, revision, timeout, cancellation, and response validation. Policy tests cover duplicate grants, unsafe endpoints, and unconfigured providers. CLI, MCP and Daemon share application query projections. The TUI consumes daemon rows on its IPC route and applies the projection rules to its loaded snapshot on the local route. Exposed writes share `VaultCommands`. MCP submits human-reviewed proposals. CLI and TUI apply supported writes after explicit user action. The smoke submits an MCP-authored workflow graph/source snapshot, verifies it remains unpublished until TUI approval, then confirms publication does not authorize or enqueue execution. Host-selected Agent routing and business storage ports have production callers. The Codex app-server adapter is selectable in production and the offline end-to-end probe verifies that route. Online authentication and managed distribution remain pending. The stdio Agent plugin uses a versioned single-call protocol and Linux Worker isolation. General-purpose plugin discovery, provider-specific scheduling budgets, and full cross-device synchronization remain planned. Representative adapter scenarios are mapped to owner-layer and adapter tests below; the matrix is not exhaustive. Feature-set identity across adapters is not a product requirement. |
| M7: production readiness | Partial | `backup.rs`, `backup_tests.rs::symlinked_default_vault_is_backed_up_from_its_canonical_directory`, `proposal.rs::symlinked_default_vault_is_bound_to_the_default_path`, `doctor.rs`, `focus_report.rs`, CI and package/smoke tasks | Backup/restore, diagnostics, reporting, and Linux packaging exist. Default Vault symlink aliases resolve to the same canonical identity for proposal binding and backup; capture restores the contents as a real directory. On this ARM64 Linux host, a freshly built release archive was extracted and its packaged binaries passed both the modeled 12-step sandbox smoke (including the new packaged Worker nonzero-exit persistence case) and the systemd user-service recovery smoke. This does not establish a clean system installation, Wayland/TUI hardware acceptance, or extended daily-use reliability. |
| M8: selective integrations | Deferred by design | Design section 22 | No acceptance work is required for initial delivery. |

Historical checkpoint, 2026-11-21: the Daemon's in-process worker startup gate and atomic
pre-release attempt invalidation were added with focused tests. The worker
waits for a Daemon Start signal before invoking its execution closure; failed
pre-release startup marks the run failed and invalidates the matching claimed
or started attempt in one transaction. The daemon test target, full
`cargo xtask check`, Agent registry validation, and example Vault validation
passed. This was an intermediate implementation state; later entries below
record production Worker process integration.

On 2026-11-21, `mcbtodo-protocol::worker` gained a strict versioned frame
contract with attempt identity, a Prepare/Ready/Start/Cancel handshake, typed
script/Agent jobs, and identity-bound results. Focused protocol tests cover
round-trip identity, unknown-field rejection, source/frame bounds, and
oversized-frame rejection. The `mcbtodo-worker` binary now implements that
worker-side handshake and reuses the shared execution adapters. A process-level
integration test launches the actual binary, verifies its Ready identity,
confirms it remains blocked before Start, and checks that pre-start Cancel exits
without returning a result. The Linux archive build and CI include the binary.
At this historical checkpoint, before the production-wiring entry below, the
Daemon did not yet launch or supervise it; execution remained on the in-process
thread path. M5 remained Partial; production envelope binding, process
supervision, cross-process fencing, cancellation/reaping, and crash-recovery
acceptance remained open.

Historical checkpoint, 2026-11-21: the Agent socket adapter and Bubblewrap script sandbox moved
from the Daemon's private modules into `mcbtodo-execution`. Its 18 focused
tests passed after the move. This establishes a reusable crate boundary for a
Worker without duplicating security-sensitive execution code. At this
checkpoint, the Worker binary did not yet have a production Daemon supervisor;
the later production-wiring entry supersedes that state.

Later on 2026-11-21, the Daemon execution path was connected to the packaged
Worker protocol. It now launches and supervises `mcbtodo-worker` for script
and Agent attempts, uses the Ready/Started/Start gate, and validates identity
before its transactional result commit. The focused real-process success test
and a startup-failure test passed. The startup-failure regression verifies
that a post-claim spawn failure ends in Failed rather than leaving a run
Running. At that checkpoint, production-path cancellation/reaping and
independent crash/restart fault injection still required explicit acceptance;
the later Linux cancellation regression documented below closes the former
test gap only.

Also on 2026-11-21, the Linux process-group termination helper was hardened to
propagate failures other than `ESRCH` instead of silently reporting cleanup
success. `terminating_worker_kills_its_process_group_and_reaps_the_worker`
starts a real parent/descendant process pair, invokes that helper, and verifies
the descendant is no longer running and the Worker child is waited. A separate
production-path regression,
`cancelling_running_script_through_daemon_reaps_worker_and_records_unknown`,
starts a sandbox script with a live descendant, sends cancellation through
`Runtime::handle`, and verifies `OutcomeUnknown`, no additional step commit,
Worker reaping, and that the observed descendants are no longer running.
Production-path cancellation/reaping is therefore covered on Linux. This
checkpoint predates the later production-supervisor readiness and result-frame
injection tests below; those later entries supersede the corresponding gaps.
Packaged-binary failure-combination acceptance remains open.

## Documentation and Workflow Verification

On 2026-11-21, licensing guidance was narrowed to match the maintainer's
statement that this is their original software: the repository does not
request ownership certificates, rights attestations, private agreements, or
identity evidence. `docs/licensing.md` covers Apache-2.0 and review of
externally sourced material. `CONTRIBUTING.md`, the PR template, harness
instructions, and registered contribution/release workflows were synchronized.
Third-party license, attribution, and notice review remains required when
external material is included.

On 2026-11-21, `cargo xtask agent validate`, `cargo xtask check`, and
`cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate`
passed in this workspace. The Markdown inventory, registered harness/workflow
documents, package names, filesystem paths, release claims, and licensing
wording were reviewed against the implementation and registry. The earlier
provenance-intake wording in this historical check is superseded by the
licensing update above. The project license is Apache-2.0; licensing guidance
is documented in `docs/licensing.md`. This is a repository-local consistency
check: it does not validate external links or replace review of third-party
license compatibility. The
documentation index links each registered workflow directly and indexes the
GitHub Actions CI and release-preparation workflows separately from the AI
registry. Release preparation runs the example Vault validation required by
the release workflow; manual dispatch validates the selected ref without
treating it as release authorization. The complete checkout includes many
example Vault records that are user-data-shaped fixtures rather than project
documentation; those fixtures are intentionally not indexed individually.
Local link target and
heading-anchor validation covered the 29 project Markdown files, including the
GitHub pull-request template and all registered harness/workflow instructions
(excluding user-data-shaped Vault fixtures). External URLs were not checked,
and the fixture content was not treated as project documentation.
The default-parallel workspace check initially exposed a race in concurrent
first-run config initialization: publishing with a hard link briefly left the
staged name and `config.toml` linked to the same inode, which a concurrent
reader correctly rejected. Unix initialization now publishes with a
same-directory no-replace atomic rename. The focused concurrency test and the
complete `cargo xtask check` passed after the fix; formatting, Agent registry
validation, example Vault validation, and Linux sandbox smoke also passed.

On 2026-11-21, a follow-up verification passed `cargo xtask agent validate`,
`cargo xtask check`, and
`cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai
validate`. A separate local-link and heading-fragment check passed across all
28 project Markdown documents, excluding user-data-shaped `examples/vault/`
records. The Linux CI workflow now runs the example Vault validation on both
native architecture runners before package validation and the packaged
binary sandbox smoke; Dependabot checks Cargo and GitHub Actions weekly without
automatic merging. These are repository workflow controls, not evidence of a
successful GitHub-hosted run or configured branch protection. Architecture
milestones remain Partial: the application crate is not yet the sole shared
business-use-case boundary, packaged-Worker protocol/fault combinations and external
side-effect reconciliation remain unaccepted, and interactive daily-use
reliability is not established. At this assessment date the workspace had no
configured Git remote; the canonical repository was subsequently created as
`https://github.com/MCB-SMART-BOY/mcbtodo`.

During a later verification pass on 2026-11-21, the default-parallel
`cargo xtask check` run had one daemon test fail with a state-directory lock
contention error; the other tests in that run passed. The exact test passed in
isolation, and the complete daemon test target passed again with 16 test
threads. A subsequent `RUST_TEST_THREADS=1 cargo xtask check` passed across the
workspace. The lock failure did not reproduce, but its cause is not established;
the development workflow requires reporting it if it recurs rather than
treating a retry alone as an explanation.

On 2026-11-21, the Daemon RunStore gained persisted attempt claims, monotonic
epochs, binding checks, restart invalidation, and atomic result/attempt
commits, and the runtime began using that path for executable nodes. Focused
tests cover fencing, restart invalidation, transaction rollback, immediate
`outcome_unknown`, and no replay. The test
`result_commit_failure_becomes_unknown_without_replay_after_restart` checks
that the runtime marks uncertainty immediately after a failed commit and that
restart does not replay the attempt. These checks establish current
single-Daemon store behavior only; Worker process integration and production
cancellation/reaping were documented in later entries. Independent process
crash/restart acceptance remains open under M5. On 2026-11-21,
`cargo fmt --all -- --check`,
`cargo xtask check`, `cargo xtask agent validate`, the example Vault
validation, and `cargo xtask smoke --bin-dir target/debug --sandbox` all
passed after this update. The smoke result verifies the current Daemon/runtime
boundary only; it does not close the independent Worker crash/restart gaps above.

On 2026-11-21, the Linux regression
`worker_crash_after_start_becomes_unknown_and_is_not_replayed_after_runtime_restart`
passed through the production Daemon supervisor. It kills a live Worker process
group after Started, verifies `outcome_unknown` with no committed step, and
reopens the RunStore to verify the attempt is not replayed. This closes the
post-Started Worker-kill case only; it does not establish malformed identity
through the supervisor or the packaged-binary failure matrix. Separately,
`exercise_interrupted_worker` in the sandbox smoke force-kills the Daemon after
observing a script side effect, captures its observable Worker descendant PIDs,
and waits until those processes exit or become zombies before checking restart
recovery/no replay. Worker startup now arms `PDEATHSIG(SIGKILL)` and validates
the expected Daemon PID to cover the race before signal setup. This proves
process termination for the sampled local tree, not rollback of any external
effect or the state of an Agent's remote service.

On 2026-11-21, `malformed_worker_readiness_frame_fails_closed_in_production_supervisor`
passed through `Runtime::spawn_worker_at`: a child process emits an invalid
protocol frame in response to Prepare, and the Daemon fails the pre-start
attempt without recording a step or retaining an active Worker.
`mismatched_worker_result_after_start_becomes_unknown_without_replay` encodes a
valid but mismatched Result frame and has a fixture subprocess write it to
stdout. The production `read_worker_messages` decoder and Started `poll_worker`
state path process that real pipe; the test verifies child reaping,
`outcome_unknown`, no committed step, and restart no-replay. The fixture is not
the packaged Worker binary, so packaged-binary failure combinations remain
unverified.

Agent registry validation requires a readable UTF-8 root `AGENTS.md`, and the
cold-offline integration test prepares all 30 registered harness/workflow
combinations. `cargo xtask agent validate` also requires each registered
workflow to have a linked name in both workflow indexes and verifies local
source paths against those links. Focused integration tests reject missing
workflow labels and stale local paths. On
2026-11-21, cache helper tests verify private nested directories, no-follow
regular-file reads, single-link ownership, restrictive permissions, atomic
replacement, rejection of static nested/final symlinks, root-level cache files,
and descriptor anchoring after a directory rename and symlink replacement.
Unix cache traversal and publication use directory-relative operations after
opening and validating each directory. The non-Unix fallback remains
path-based and has not received equivalent race-resistance testing.

## End-to-End Evidence

`xtask/src/smoke.rs` runs the fixed Rust OS page-table scenario from design
section 23. `cargo xtask smoke --bin-dir target/debug --sandbox` passed on
2026-11-21 in this Linux workspace. The assertions cover:

| Design step | Smoke evidence |
| --- | --- |
| 1. Long-lived Project, active period, and deadline | `exercise_planning`: MCP project listing and calendar assertions for the non-busy active period and deadline. |
| 2. AI proposal for four WorkUnits | `exercise_planning`: MCP Graph Diff preview and proposal submission. |
| 3. DAG review and approval | `exercise_planning`: parallel branches/join assertions and interactive TUI approval; verifies all four Markdown WorkUnits are published. |
| 4. Scheduled calendar block | `create_time_block_in_tui` and the subsequent calendar projection assertion. |
| 5. Focus survives TUI exit and produces a report | `run`: daemon timer start, TUI exit, elapsed-time advance, pause/stop, JSON and Markdown report checks. |
| 6. Published workflow bound to the test WorkUnit | `exercise_sandbox`: publish fixture workflow and bind its immutable revision. |
| 7. Zoned Cron and missed-run policy | `exercise_cron`: Asia/Tokyo expression, `run_once`, pinned revision, and next-run instant. |
| 8. Sandboxed execution and artifacts | `exercise_sandbox`: authorized scheduled run, typed TestResult, and stdout/stderr artifact checks. |
| 9. Failure branch and constrained Agent review | `exercise_agent`: deterministic mock Agent, denied-before-authorization check, and approve/reject decisions without unauthorized Vault writes. |
| 10. User review across views | Graph proposal approval and Agent workflow decisions are driven through the TUI; current smoke does not assert every view/focus transition from the prose scenario. |
| 11. Evidence-backed completion and report | `exercise_sandbox` checks run/revision-bound Evidence and the completion event; `run` checks the daily Focus report. |
| 12. Crash between external effect and durable result | `exercise_interrupted_worker`: force-kills the daemon after observing the script side effect, asserts sampled Worker descendants exit, then asserts `outcome_unknown` and idempotent resubmission. This verifies local process cleanup and persisted state recovery/no replay, not reversal or reconciliation of the external effect. |
| MCP workflow publication boundary | `exercise_planning` submits exact graph/source bytes over MCP, verifies no revision exists while pending, and approves in the TUI; `run` verifies no run was auto-enqueued and a manual run is refused without script authorization. |
| Backup and restore continuity | `run`: restores into another home and checks proposal receipt, completion events, workflow artifacts, runs, and notifications. |

Steps 6, 8, 9, 11's workflow Evidence assertion, and 12 require `--sandbox`;
the ordinary smoke path does not claim those checks. The Agent is a protocol
test double, and the scenario uses deterministic fixture dates and data.

On 2026-11-21, the sandbox smoke added a packaged-Worker crash-after-effect
scenario: it kills the real `mcbtodo-worker` after the sandbox writes an
external marker, confirms the Daemon remains alive, verifies
`outcome_unknown` with no committed step, then restarts the Daemon and confirms
the uncertain run and marker are not replayed. The same smoke now walks the
bounded workflow-notification pages when checking backup continuity; the prior
assertion inspected only the newest page and falsely reported a missing older
notification after sandbox scenarios generated more than one page. The updated
Linux sandbox smoke passed. This adds one packaged-Worker fault case but does
not establish combined malformed-protocol/process-fault acceptance or
integration-specific reconciliation of external effects.

The smoke workflow portion still publishes its executable fixture through the
CLI for scheduling and sandbox execution. The MCP-authored snapshot journey
separately covers Base64 source capture, pre-approval non-publication, TUI
approval, and the boundary between publication and script authorization.
Focused tests continue to cover rejection, exact-byte publication, retry, and
cross-home backup/restore of a pending snapshot.

On 2026-11-21, `cargo xtask package --bin-dir target/release` produced an
AArch64 archive on this ARM64 host. After extraction, the packaged service unit
matched the source unit byte-for-byte, and
`cargo xtask smoke --bin-dir <extracted>/usr/bin --sandbox` passed. The packaged
release binaries also passed `cargo xtask smoke-systemd --bin-dir
<extracted>/usr/bin`; this exercises a transient systemd user service, kills
the daemon during a running focus session, and verifies recovery to
`needs_review` plus JSON and Markdown reports. The archive was validated as an
extracted artifact, not installed into the system's `/usr/bin` or user unit
directory. Clean installation and extended daily-use reliability remain open.

On 2026-11-21, a separate temporary HOME was initialized twice with the
release binary. The config remained unchanged, config and workspace directories
were mode `0700`, the config file was mode `0600`, and `doctor --json` reported
a healthy workspace with the stopped daemon as `offline`. This first-run
acceptance is now part of `cargo xtask smoke`; it verifies the user's directory
layout and initialization contract, not the privileged package installation
or an interactive session in the target desktop environment.

## Platform and Publication Boundary

The package checks in this section predate publication. The checked-in
release record and channel status live in the
[distribution guide](../../distro/README.md#release-status).

The repository declares Linux x86_64 and AArch64 as its release targets, and
CI uses native Linux runners for both. The daemon implementation is Linux-only;
the release archive includes a systemd user unit. macOS and Windows native
CI evidence applies to the foreground operations listed in the
[November 23 CI follow-up](#native-ci-verification-follow-up-2026-11-23).

The package archive and smoke checks demonstrate build and staged-artifact
behavior, not a published or installed release. The checked-in workflow does
not create GitHub Releases or publish crates.io packages. Cargo workspace
packages declare the Apache-2.0 SPDX identifier, include the workspace license
text in their package archives, and have package-specific descriptions. The
publishable workspace packages passed `cargo package --workspace --exclude
mcbtodo-xtask --locked --no-verify --allow-dirty` on 2026-11-21. Package
manifests provide descriptions and docs.rs documentation targets. The package
verification command checks both SPDX metadata and the full Apache license in
each nested crate archive, also requiring each package-local `LICENSE` to
match the workspace copy byte for byte. This avoids redundant Cargo
`license-file` metadata while keeping each published archive self-contained.
The canonical repository URL is configured in workspace metadata.
Third-party license compatibility and package-content reviews remain release
preparation work. On 2026-11-22, `cargo publish --dry-run --workspace --locked
--no-verify --allow-dirty` packaged all thirteen publishable crates and Cargo
aborted each upload as expected. `cargo xtask verify-crate-packages` verified
the Apache-2.0 metadata and license entries for all thirteen archives.
`--no-verify` skips isolated builds of the extracted packages against
registry dependencies. An earlier verification attempt stopped at
`mcbtodo-vault` when the registry-resolved `mcbtodo-domain` lacked
`InboxEntry::task_id`. Initial publication and isolated verification must
proceed in dependency order, with maintainer authorization before any real
publication.

## Cross-Cutting Architecture Finding

WorkUnit completion evidence now requires a persisted workflow step trace with
`status = "succeeded"` as well as the existing revision-binding check. Failed,
skipped, missing, and malformed traces are rejected before application-layer
publication. The CLI has focused shape tests, and the application layer already
tests that rejected evidence leaves the WorkUnit unchanged.

On 2026-11-21, the production `Server::open` and `Runtime::open` boundaries
were tightened to accept one `WorkspacePaths` value and derive their state,
socket, focus database, and watcher paths from it. A focused test opens the
production constructor against a temporary home and verifies the socket and
both SQLite databases are created under that workspace. Tests that deliberately
inject arbitrary endpoint paths use test-only constructors. An explicit CLI/TUI `--vault` selection does not reconfigure the
background Daemon: watcher, reminders, and WorkUnit-completion triggers remain
bound to the default Vault. External Vault background service is not currently
implemented.

On 2026-11-21, CLI Vault, workflow authoring/runtime, and completion-evidence
paths were aligned to the single `WorkspacePaths` instance created at the CLI
entry point. `workflow_commands_use_the_supplied_workspace_state_directory`
publishes and lists a revision using an explicit temporary home and verifies
the revision file is under that workspace's state directory. The source audit
found `WorkspacePaths::discover()` only at CLI entry points, not in those
downstream command handlers. `cargo fmt --all -- --check`, `cargo xtask agent
validate`, `cargo xtask check`, and example Vault validation passed after the
change. This covers the workflow CLI path and workspace checks; it is not a
claim that every application boundary has an end-to-end alternate-home test.

On 2026-11-21, default-Vault identity enforcement was moved out of the shared
`mcbtodo-application` command: whether a selected Vault is the configured
default is a workspace/path policy, not an application business rule.
`WorkspacePaths::is_default_vault()` compares canonical directory identities
and accepts symlink aliases to the configured default. CLI, TUI, proposal
intake, and proposal application enforce this policy at their workspace-aware
boundaries before creating or publishing reminder writes; application commands
remain reusable without home-directory assumptions. This prevents a
successful-looking reminder write that the background Daemon would never scan.
Other foreground edits to external Vaults remain supported; operating a
background service for them remains unimplemented. Platform path tests cover
external-Vault rejection and symlink-alias identity, while adapter tests cover
the affected write flows.

The workspace already has the intended dependency direction at the crate level:
`mcbtodo`/`mcbtodo-daemon` depend on `domain`, `vault`, `workflow`, `platform`, and
`protocol`. The `application` crate owns shared read projections and
revision-bearing query results, plus several shared business write commands.
It is not yet the complete application boundary described by the design.

The frozen first-release process topology is implemented: the Daemon launches
and supervises a local Worker for script and Agent attempts, and Linux tests
cover production cancellation, Worker reaping, observed descendant termination,
a Started Worker SIGKILL that becomes `outcome_unknown` without replay after
Runtime restart, and Daemon-death smoke containment of sampled Worker
descendants. Production supervisor tests now cover malformed readiness and a
mismatched Result through a fixture subprocess and the production pipe reader.
An oversized trace regression also verifies that a Worker attempt is
invalidated atomically when its run fails. A freshly extracted Linux release
archive passes the sandbox smoke's nonzero script-exit case through its
packaged Worker, including durable failed-step and trace-reason assertions.
Packaged malformed-frame and combined-fault cases, plus external side-effect
reconciliation, remain unaccepted.
Parent-death signaling stops the local process tree but cannot undo or reconcile
external side effects. RunStore epochs are not Worker leases and do not fence
external effects from a disconnected process.
Distributed Worker clusters are explicitly outside first-release scope.

`WorkspacePaths` centralizes the intended home layout. Initialization and
platform-mediated user-config reads validate that `.config` is a real,
current-user-owned directory not writable by group/other users, and that
`.config/mcbtodo` is a private real directory with the same ownership. Config
and keymap reads share a 1 MiB-bounded, final-component no-follow open; the
opened file must be current-user-owned and not group/other-writable. Agent
policy has its own bounded parser and ownership/mode checks. Tests cover a
post-initialization config-directory symlink substitution, unsafe `.config`
permissions, group-writable config, hard-linked config and state files, and
rejecting paths outside the application config directory. This remains a
scoped defense, not a complete filesystem trust boundary: it does not pin
every ancestor with directory file descriptors, prevent same-user concurrent
path replacement, constrain hard links in Vault/runtime storage, validate
arbitrary caller-supplied Vault roots, or unify lock/cache/revision path
handling. Do not infer that these checks make every external or runtime path
safe.

Proposal binding canonicalizes both the selected Vault root and the configured
default Vault root, then requires an exact path match. A default-root symlink
therefore retains default binding; backup records the resolved directory's
device/inode, opens the canonical real directory without following a
final-component symlink, and rejects it if the opened identity changed.
Restore materializes a real directory. Focused regression tests cover
symlinked-root binding, backup and proposal restore, and replacement detection.
Symlinks inside the Vault tree remain rejected. External Vaults are still
excluded from default-only proposal snapshots and backups.

The daemon now shares Vault's debounced inotify watcher with the TUI and keeps
the last successfully validated snapshot when an external edit is invalid.
Reminder definitions are projected from that snapshot and passed to the
background occurrence scanner; a generation token discards in-flight results
from superseded snapshots. Due occurrences enter the queryable notification
inbox and a transactional desktop-delivery outbox together. The outbox retries
helper errors with bounded exponential backoff, recovers in-flight work after
restart, and stops after five attempts. This is at-least-once delivery across a
crash between the helper side effect and durable acknowledgement, not exactly
once. Occurrences outside the 24-hour catch-up window are not materialized.
This avoids reminder-specific Vault reloads while preserving asynchronous
scanning. The daemon still has no general indexed query service, and
CLI/TUI/MCP still load Markdown snapshots independently.
Calendar query-to-DTO projection is shared in `application`; the TUI projects
its already-loaded snapshot instead of rebuilding borrowed calendar entries in
each view. Calendar-row focus identity now includes the object UUID, calendar
kind, and concrete occurrence. Month/Week transitions retain a calendar
occurrence identity independently of the source document UUID, and selecting
a document in Outline, Graph, or Inbox clears that calendar focus. Exact
restoration is covered for recurring entries and multi-day all-day events
across Agenda-to-Day navigation and Vault reload; Week-to-Day navigation is
covered for a multi-day timed event selected on a continuation date. Focused
tests cover Agenda round trips through Month and Week, including restoration
of a later recurring occurrence on a multi-day Agenda range, as well as an
Agenda/Month/Week/Day/Outline round trip retaining document identity in
Outline. The full cross-view transition matrix, other multi-day entry types,
and interactive end-user session remain unverified.

The business entrypoints now share a broader application boundary, but still
perform use-case work independently for some reads and interactions:

- `apps/mcbtodo/src/main.rs` uses application queries for validation, Outline,
  Graph, and the ordinary single-day Calendar command; `doctor` uses the same
  `VaultQueries::validate` use case while keeping environment diagnostics in the
  adapter. Focus reports use `VaultQueries::focus_report_context` to validate a
  Project filter and obtain Project/WorkUnit metadata from one snapshot; daemon
  session reads and output formatting remain in the CLI adapter. Export and TUI startup
  still load `Vault` because they need storage-backed document access.
  `vault_cli.rs` serializes Inbox listing and obtains expected write revisions
  through application projections over the already-loaded snapshot, and routes
  Project/WorkUnit
  creation, Task/Inbox capture, completion, workflow binding, deadlines, time
  blocks, reminders, Inbox-to-Task conversion, and recurring Task occurrence materialization
  through application commands. iCalendar parsing remains in its CLI adapter,
  which translates to application-owned `CalendarEventDraft` values; the
  shared application command validates all text and delegates atomic batch
  publication to Vault. Workflow validation, simulation, publication, and
  revision lookup use the application workflow use cases.
- `apps/mcbtodo/src/mcp/tools.rs` uses application queries for project, task,
  WorkUnit, Inbox, calendar, and Graph Diff preview tools. The proposal
  subsystem uses the same Graph Diff calculation and application task-capture
  and Inbox conversion commands while retaining its snapshot, queue, and
  expected-revision coordination.
- `crates/tui/src/tui/mod.rs` and `tui/creation.rs` load/reload `Vault` for
  user actions. Project/Event creation, Task capture, deadline edits,
  time-block/reminder creation, Inbox-to-Task conversion, and WorkUnit dependency edits use
  application commands. The Inbox view limits its actionable list to entries
  without a Project and submits the snapshot revision with the selected
  Project; Vault creates a deterministic Task and retains the Inbox source.
  Stale revisions require an explicit reload and retry. The Task
  Graph, Outline, and Inbox views consume owned application projections of the
  validated DAG and document summaries rather than rebuilding business
  projections in the TUI; Vault remains available for source paths and document
  editing. Calendar, Agenda, and Timeline views now share the application
  calendar projection and keep layout-specific ordering and rendering in TUI.
  Picker path matching resolves paths through Vault without placing storage
  paths in the application DTO. Reminder and timer target selection use the
  service Outline in a connected session. Time-block selection uses its
  WorkUnit rows, including their parent labels and revisions. TUI keeps hierarchy
  rendering and passes the observed revision to the write command.
  The edit key and `:edit` now resolve the selected UUID through the service
  in a connected session. IPC coverage exercises document moves and exact
  Unix path bytes. A TUI socket test exercises a server-only document and
  a disconnected lookup. After startup, service change markers and manual
  reload refresh the service projections using their existing queries. The
  connected reload test covers focus retention for a reordered service
  response with the local Vault path unavailable. The default Linux session
  opens without a local Vault snapshot. The executable smoke checks that the
  TUI opens and reports the offline service even with invalid default Vault
  Markdown. A connected smoke test edits a project, breaks and repairs its
  Markdown, and restarts the daemon with the TUI still open. External Vault
  sessions keep a local file watcher.
  Proposal confirmation runs in the terminal crate. The queue API rechecks the
  reviewed record under lock and is independent of terminal I/O.
  Dependency-change validation,
  readiness impact, and the observed target revision come from the application
  preview; publication still uses the revision-checked application command and
  Vault writer lock.
- `crates/application/src/proposal.rs` owns proposal snapshots, validation,
  submission, review, idempotency, and apply-state decisions. The typed
  `ProposalStore` and `ProposalWriter` contracts give it a single-writer
  scope across decision validation, intent, and receipt. Client retains the
  compatibility facade and the private JSON queue, including locking, atomic
  writes, and backup. Enqueue resolves the target kind, title, and revision
  through `VaultQueries`. Inbox triage validates its Project in the same
  snapshot. Graph Diff review gets its target and all related revisions from
  one snapshot. Apply calls shared commands for Task capture, WorkUnit
  completion, Inbox triage, deadlines, time-blocks, reminders, and Graph Diff
  publication. Vault revalidates the revision tokens under its writer lock.
  Inbox recovery spans two separately published Markdown documents.
- Workflow proposal approval calls the workflow publication use case with the
  reviewed snapshot. A fresh review can complete an `Applying` workflow
  proposal because publication is idempotent by snapshot hash.
- `crates/application/src/workflow_execution.rs` routes workflow Task creation
  through shared application query and command APIs. The query returns an opaque Project
  revision token; Vault still checks it under the writer lock. Completion-poller
  Vault reads are infrastructure for the bounded event stream, not unshared
  business writes.

Adapter parity means that adapters which expose the same business scenario
preserve its domain rules, revision behavior, and observable result; it does
not require identical command sets or interaction flows. TUI projections over
an already-loaded validated snapshot, CLI-only iCalendar parsing, proposal
queue file I/O, and daemon event polling are intentional ownership
differences. The representative scenario matrix below names shared scenarios
and links them to owner-layer and adapter-level evidence. Its remaining
limitation is scope: it is not an exhaustive command inventory, and future
adapter work must extend it for newly shared scenarios. Do not add a general
query/index service or duplicate Vault loads to make adapter feature sets
identical.

## Target Boundary

Complete the workspace `application` crate as the shared business use-case
boundary. It should own typed commands, queries, domain validation/orchestration,
and result types. Adapters should translate their transport/input into these
types and render the result; they must not independently compose business
Vault operations. Storage snapshot validation, event-log access, and atomic
bulk publication may remain Vault APIs when they are storage-specific contracts.
`application` may depend on `domain`, `vault`, `workflow`, `platform`, and
`protocol` where required. Those lower-level crates must not depend on
`application` or an adapter. Queries that load a Vault return owned DTOs so
callers do not depend on Vault document lifetimes; snapshot-based projection
functions are also available where an adapter already owns the validated
snapshot.

Recurring Task occurrence materialization, atomic iCalendar import, and proposal
Graph Diff publication now enter through `VaultCommands`. The parser remains in the CLI adapter because
the input format is transport-specific; the application owns its neutral
`CalendarEventDraft` and shared Markdown validation. Revision checking,
locking, stable occurrence identity, and atomic directory publication remain
inside Vault. Application fixture tests cover capture, create,
completion, deadline, time-block, reminder, dependency, Inbox conversion,
recurring occurrence materialization, and invalid-batch rejection; adapter
tests cover the corresponding CLI and proposal flows. Task capture applies the
same title/body policy as the other application create commands, with a
regression test proving invalid text is rejected before Vault publication.
Maintain an explicit scenario-to-adapter coverage matrix when expanding an
adapter, and add parity assertions only for scenarios that adapter exposes.
Storage-specific snapshot, locking, Markdown parsing, and atomic publication
stay inside Vault.

## Evidence Limits

`cargo xtask check`, the example Vault validation, and the sandboxed workspace
smoke establish build, lint, unit/integration-test, registry, fixture, and one
modeled end-to-end scenario on this Linux host. The release archive and its
packaged binaries were exercised natively on this ARM64 host. The sandboxed
smoke uses a deterministic mock Agent and fixed example data. These checks do
not establish behavior on other target machines, interactive Wayland/tmux
terminal usability, extended daily-use reliability, or parity for every
business operation. Those claims require dedicated platform and user-session
evidence.

## Representative Adapter Coverage

This matrix records cross-adapter behavior for representative shared
scenarios. It is not an exhaustive inventory of every command, and a blank
adapter cell means that entry point does not currently expose that scenario,
not that it should necessarily do so.

| Scenario | Application/Vault owner evidence | CLI | TUI | MCP | Adapter-specific contract |
| --- | --- | --- | --- | --- | --- |
| Calendar projection | `crates/application/src/lib.rs::tests::calendar_projection_is_owned_and_uses_display_timezone` | `apps/mcbtodo/tests/cli.rs::same_documents_drive_calendar_outline_and_dependencies` | `crates/tui/src/tui/calendar_tests.rs::daemon_calendar_uses_the_same_rows_for_render_selection_and_refresh` and local Day/Week tests | `apps/mcbtodo/src/mcp/tests.rs::modern_stdio_reads_fixture_projections_without_a_handshake` | The TUI reuses IPC rows on the Linux default route and its validated snapshot on the local route. Each adapter chooses its window and presentation. |
| Inbox triage | `crates/application/src/lib.rs` triage command tests and Vault persistence tests | `apps/mcbtodo/tests/cli.rs::inbox_capture_list_and_triage_are_a_complete_cli_workflow` | `crates/tui/src/tui/inbox_tests.rs::{inbox_view_lists_entries_and_triage_uses_the_observed_revision,inbox_uses_the_entry_and_project_seen_over_ipc}` | `apps/mcbtodo/src/mcp/tests.rs::inbox_triage_proposal_is_revision_bound_idempotent_and_review_only` | CLI applies the write locally. The TUI uses IPC on the Linux default route. MCP queues a revision-bound proposal for review. |
| Deadline change | `crates/application/src/lib.rs::tests::deadline_command_publishes_and_returns_the_new_revision` | `apps/mcbtodo/tests/cli.rs::vault_commands_set_and_clear_a_deadline` | `crates/tui/src/tui/deadline_tests.rs` covers local editing, stale IPC refresh, timestamp preservation, and uncertain writes. | `apps/mcbtodo/src/mcp/tests.rs::deadline_proposals_are_idempotent_revision_checked_and_leave_vault_unchanged` | Default-Vault TUI uses IPC on Linux. `deadline_edit_checks_observed_revision_and_writer_lock_over_ipc` verifies conflict handling and set/clear through the socket. MCP queues a revision-bound proposal. |
| WorkUnit dependency graph | `crates/application/src/lib.rs` dependency preview and command tests and `crates/vault/tests/persistence.rs` graph validation tests | `apps/mcbtodo/tests/cli.rs::vault_commands_create_and_schedule_work_with_dependency_checks` | `crates/tui/src/tui/calendar_tests.rs::{graph_dependency_edit_previews_then_confirms_or_cancels,graph_opens_the_selected_daemon_work_unit_absent_from_local_snapshot}` | `apps/mcbtodo/src/mcp/tests.rs::graph_diff_previews_parallel_units_and_rejects_cycles_without_writes` | The Linux default-Vault TUI sends preview and confirmation separately. MCP Graph Diff submission goes through proposal review. |
| Workflow snapshot review and publication | `crates/application/src/workflow.rs::tests::validation_publication_and_revision_access_share_one_use_case`; `crates/workflow/tests/publication.rs` | Workflow CLI flows in `apps/mcbtodo/src/workflow_runtime_cli.rs` | `crates/tui/src/tui/proposal_review.rs` workflow proposal tests | `apps/mcbtodo/src/mcp/tests.rs::workflow_draft_tool_captures_exact_base64_sources_idempotently_for_review`; `xtask/src/smoke.rs` | MCP submission remains unpublished until TUI approval; publication does not grant script authorization or enqueue execution. |

The owner-layer tests establish shared validation and persistence behavior;
adapter tests establish how each exposed entry point applies those rules and
preserves its own safety contract. Continue extending this matrix when an
adapter gains a shared scenario. Do not treat intentional differences in
parsing, proposal approval, snapshot ownership, or presentation as parity
failures.

On 2026-11-23, `cargo xtask check` passed 702 tests on Linux AArch64 with
deadline editing routed through the Daemon for the default Vault. This
predates the split between local snapshots and connected sessions described
above.

### Stdio Agent plugin slice, 2026-11-23

Linux AArch64 `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` passed 728
unit and integration tests. The default workspace binary validated
`examples/vault`. `cargo xtask smoke --bin-dir target/debug --sandbox` exercised
the CLI, Daemon, and Worker with an isolated stdio Agent probe. The smoke
covered a missing grant, a capability mismatch, valid outputs, a malformed
result, and a plugin that returned a result and then exceeded its deadline.
The last two cases produced `outcome_unknown`. The probe also checked that it
could not create a TCP listener or access `/home` or `/proc`.

Local archives for all 16 publishable packages passed Apache-2.0 metadata
and `LICENSE` verification. This slice verifies a single-process-per-call
Agent extension on Linux AArch64. General plugin discovery, additional plugin
roles, streaming, and non-Linux sandbox adapters remain planned.

### Shared creation, timer, and Workflow commands, 2026-11-23

Creation forms pass their UUID, validated date or time, and observed revision
to the shared client. CLI and TUI use the same timer operation type. Workflow
list shortcuts and `:workflow` commands dispatch the same actions. Approval and
rejection open a review, and only its explicit confirmation issues the decision.
The CLI, evidence lookup, and TUI share the Workflow transport call.

On Linux AArch64 the creation and timer slice passed 728 tests, and the Workflow
slice passed 729 tests under `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check`.
Both passed example Vault validation and the sandbox workspace smoke, including
default TUI launch in a temporary home with an empty executable search path.

### Typed Workflow client boundary, 2026-11-23

The terminal calls the shared client's Workflow list, inspect, step, and
decision operations. Its direct `mcbtodo-protocol` dependency is test-only.
`cargo tree --locked -p mcbtodo-tui -e normal --depth 1` confirms the production
dependency boundary. Completion evidence in the CLI reuses inspect and step.
Client IPC tests cover a repeated page cursor, mismatched run UUIDs, forwarding
the approval review token, and a rejected step request.

On Linux AArch64, `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` passed 733 tests.
Agent registry validation, example Vault validation, and the sandbox workspace
smoke passed.

The CLI now uses the same typed operations for `workflow runs`, `inspect`,
`trace`, `approve`, and `reject`. The list keeps its JSON envelope and the
inspect output still includes `approval_review` for approvable runs. The
workspace check and sandbox smoke passed again with the shared CLI paths.

Workflow page loads now run outside the terminal thread. A held-response test
verifies that navigation and quit remain available, refresh discards a queued
older page, and the replacement list preserves selection by run UUID.
Linux AArch64 workspace checks passed 734 tests. Example Vault validation and
the sandbox workspace smoke passed.

The trace view uses the same typed commands for step navigation and reload
from the command prompt and keyboard shortcuts. A test verifies the run UUID,
step index, and the active panel requirements for dispatch. The Linux AArch64
workspace check passed 735 tests, and the example Vault and sandbox smoke passed.

Workflow pages, step reads, and approval previews now share one background
reader slot. The terminal consumes typed replies during its event loop. A
delayed Unix socket test covers changing selection, pressing Escape, leaving
and reopening Workflow, and confirming with the token from the loaded run.
The Linux AArch64 workspace check passed 736 tests. Example Vault validation,
Agent registry validation, and the sandbox smoke passed.

Confirmed decisions now submit in the background. A delayed receipt test
verifies that navigation and view changes remain responsive, that only one
decision is submitted, and that a matching receipt updates the run. A lost
receipt reports the run UUID and advises inspection before retrying. The
shared client distinguishes a conflict response from an ambiguous internal
error. The Linux AArch64 workspace check passed 738 tests. Example Vault
validation, Agent registry validation, and the sandbox smoke passed.

### Proposal Application, 2026-11-27

On Linux AArch64, candidate `97e0c14f66fe08206b5bbfea93d439b488809b56`
passed 751 workspace tests and the sandbox smoke with real PTYs. The Inbox
journey opened version 1 proposal records written by the Workflow Application
baseline and kept their bytes during reads and intake replay. It exercised TUI
approval, CLI revision rejection and receipt replay, and backup and restore into
a second home. Separate tests injected intent and receipt failures and verified
ordinary `Applying` fencing and same-hash workflow recovery. See the
[acceptance report and raw logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/proposal-application/REPORT.md).

### Proposal commands, 2026-11-24

Proposal list shortcuts and `:proposal refresh` and `:proposal review`
dispatch the same typed actions. Detail shortcuts and `:proposal approve` and
`:proposal reject` carry the same record used to render the detail.
The prompt keeps the list or preview visible, and cancel returns to the same
context. A list or decision command cannot act on the selection behind an
open preview or on a read-only detail. Approval hands off that record to the
terminal confirmation. The queue compares it under the queue lock before
applying or rejecting. A conflict closes the stale detail and asks for a new
review.

The Linux AArch64 PTY smoke changed a pending proposal under the same UUID
after displaying the detail and, in separate approval cases, while `apply`
confirmation was waiting. Six cases cover both shortcuts and both commands.
Each case verified that the conflict left the queue and fixture Vault
untouched and that reopening the latest record allowed the decision. The
client regression also verified final-status conflicts and unchanged legacy
receipt replay. `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` passed 741 tests.
Agent registry validation, example Vault validation, and sandbox workspace
smoke passed.

### Historical workflow revision, 2026-11-24

The unmodified `a429008` binaries published a revision for the Sv39 mapping
WorkUnit and recorded its approval, conditional trace, report artifact,
completion event and pending deadline proposal in a disposable Vault.
The current Daemon resumed the approval from the original Daemon's SQLite
state. The trace, report bytes and stable event fields matched the capture.
The backup/restore check also compared the full event, bound Markdown,
snapshot bytes and pending proposal, and retried the run and proposal IDs
without creating duplicates.

Changing the condition from equality to inequality while retaining compiler
semantics v1 failed the historical step 3 check. Changing the compiler
semantics version to v2 caused binding and restore to reject the v1 snapshot
before changing the WorkUnit or publishing the restore destination. The
fixture covers this approved host workflow path. Other historical graphs,
approval outcomes and external executors require separate captures.

On Linux AArch64, `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` passed 741
tests. Agent registry validation, example Vault validation and the sandbox
workspace smoke passed.

## Vault coverage and graph updates (2026-12-17)

Linux AArch64, Rust 1.100.1, local branch based on `21586d0`. The
[coverage cases](../../crates/vault/tests/coverage.rs) exercise local loads,
staged validation and export rejection. [CLI tests](../../apps/mcbtodo/tests/coverage.rs)
cover capture, preflight and restore refusal. The
[rehearsal tests](../../crates/vault/tests/migration_preview.rs) cover recurring
items, Inbox conflicts, occupied targets and immutable completion history.
The example and two fixture Vaults switched and rolled back in temporary
directories with 3, 4 and 7 items. [Offline backup tests](../../apps/mcbtodo/tests/workspace_rehearsal.rs)
cover proposal conflicts, focus sessions and completion history.

[Service tests](../../crates/application/tests/vault_stages.rs) and
[session tests](../../crates/vault/tests/session.rs) cover same-size edits with
preserved mtime, shared dependents, retained observations, overwrites,
invalid input and last-good reminder refresh. [Projection tests](../../crates/vault/tests/projection.rs)
compare canonical bytes with fresh exports. [Release measurements](vault-stages.md)
separate command, graph, protocol and watcher costs. The workspace passed
855 tests with defaults and 843 with default features disabled, including the
feature-off domain fallback. Both all-target Clippy checks, the agent registry
and the example Vault validation passed. Production v2 migration,
power-loss recovery during a switch, real daily edit traces and desktop
latency remain unverified.

## Shared Vault views (2026-12-17)

The default Linux daemon and TUI now use [one versioned observation](vault-views.md)
for the graph, calendar, outline and picker. The same observation refreshes
the daemon's reminder definitions. The local release probe validated 2,664
responses against independent native projections. All 78 earlier graph
scenarios retained the same frame counts and SHA-256 digests as the snapshot
reader. A temporary HOME with the Rust OS fixture exercised a real daemon
and terminal, automatic refresh after an atomic rename, search, selection,
reload and calendar window changes. Workspace checks passed with 882 tests
by default and 861 with default features disabled. This evidence covers
local behavior only. Large cases are synthetic, socket and display time
are outside the measurements, and independent write preflight remains linear.
### WorkItem field reads, 2026-11-25

The Phase 1 candidate builds on `613fd5899b13124b5cbd05815e898be0de810d16`.
CLI and read-only MCP share a detailed UUID projection for v1 Task, v1
WorkUnit and v2 WorkItem. The mixed fixture covers six Markdown documents,
five WorkItem rows and five matching source-byte SHA-256 revisions. It
preserves zero-minute v1 estimates, date and date-time planning data,
ordered dependencies, block availability, binding hashes and ordered Evidence.
The [storage field matrix](storage-and-sync.md) records default values,
source-schema availability and native command write support.

On Linux AArch64, `cargo fmt --all -- --check`, `git diff --check`,
`cargo xtask agent validate`, `cargo xtask check` and
`cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate`
all exited 0. The workspace check passed 765 tests, including an Outline IPC
regression for a document with over 64 KiB of detailed Evidence.

With temporary copies of `tests/fixtures/work-item-fields` and a temporary
home, these commands used the compiled CLI. Each command used
`target/debug/mcbtodo --vault "$vault" --timezone Asia/Shanghai`.

| Arguments | Exit | Result |
| --- | --- | --- |
| `vault list-work-items --all-schemas` | 0 | Five mixed rows. |
| `vault list-work-items --id 40000000-0000-4000-8000-000000000001` | 0 | Exact row from the list. |
| `vault list-work-items` | 0 | Two native rows. |
| `vault work-item-evidence --id 30000000-0000-4000-8000-000000000002` | 0 | Recorded v1 binding and Evidence. |
| `calendar --date 2026-11-25 --json` | 0 | Non-busy planning dates and busy/free blocks. |
| `mcp serve < "$requests"` | 0 | `tools/list` and calls to `list_work_items`, `get_work_item`, `list_work_units` and `calendar_day`. |
| `vault complete --unit 40000000-0000-4000-8000-000000000001` | 1 | Legacy completion rejects a native UUID. |
| `vault set-work-item-status --id 40000000-0000-4000-8000-000000000001 --revision "$revision" --status completed` | 0 | Native fields and UUID retained, with a new revision and zero v1 completion facts. |
| `vault complete --unit 30000000-0000-4000-8000-000000000001` | 0 | Completes the unbound v1 unit on a separate fixture copy where its starting status is `todo`. |
| `vault completion-events` | 0 | Exactly one v1 event on that separate copy. |

Comparisons using `jq -e` confirmed equality of CLI and MCP list, get and
calendar results. Discovery marked the new tools read-only. An invalid UUID
returned a tool error. Reads preserved all fixture bytes and left the
temporary home empty. Native completion preserved every v1 document byte.
The workspace tests still exercise v1 successful-step Evidence validation,
journal replay, workflow event delivery and timer recovery.

The detailed CLI and MCP reads are **Verified** on Linux AArch64. Native
command writes for the added planning fields, binding and Evidence, plus
MCP WorkItem writes, are **Unsupported** in this slice. Later slices can
address explicit migration and write contracts, query pagination for large
Vaults, and native workflow integration with its own completion semantics.
Cross-platform runtime verification and production-scale performance
measurement remain open.


### Phase 0 Inbox Vault journey, 2026-11-24

The Linux workspace smoke already exercises Rust OS calendar projection,
Graph Diff review, workflow execution and recovery. The historical workflow
fixture adds a published revision, its recovered run and a pending deadline
proposal. The Inbox journey adds a continuous path from capture to a restored
decision using the same default Vault across CLI, MCP stdio and TUI.

```sh
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
cargo xtask smoke-vault-journey --bin-dir target/debug
```

The runner copies `tests/fixtures/vault` into a temporary HOME and generates
the extra Project, Inbox entry and opaque attachment there. It reuses the
workspace smoke's CLI, MCP and PTY helpers. Standard `cargo xtask smoke`
runs this journey with or without `--sandbox`. The standalone command runs
without Bubblewrap or Nushell.

CLI and MCP return the same Inbox UUID and revision. The TUI shows the
unassigned entry and the exact reviewed UUID, Project and revision before
approval. Approval retains the source and creates one `todo` Task with
the derived UUID. An interactive CLI attempt to approve a competing
proposal reports the stale revision and leaves both Vault content and
proposal state unchanged. Replaying the accepted MCP request before and
after approval, and again after restore, returns its original receipt.

Restore into a second temporary HOME is checked by relative path and byte
content for every Vault file, including the hidden binary attachment. The
root `.mcbtodo-vault.lock` is excluded as runtime state. The restore also
preserves both proposals, their applied and pending states, and the
Inbox–Project and Task–Project relations. The restored TUI shows an empty
unassigned Inbox and the Task in the Outline.

This sample covers one Linux default-Vault Inbox journey. Direct TUI
assignment, interruption between publishing the Task and updating the
Inbox source, external Vaults, and a complete deadline set/clear journey
remain outside this sample.

On Linux AArch64, both standalone smoke commands and the full workspace
smoke with each sandbox setting passed. `MCBTODO_REQUIRE_SANDBOX=1 cargo
xtask check` passed 741 tests. The agent registry, example Vault, and focused
CLI, MCP and TUI Inbox regressions also passed.

The follow-up proposal availability check reproduced two failures on candidate
`533188db69c61b7e791370a349e7f2fed8aa8d50`. A failed list read left stale rows
and the Enter hint visible. An Applying workflow review dispatched a reject
request. The Linux AArch64 PTY smoke verified that both review entry points
stay inactive during a failed refresh and the selected UUID returns at its new
row after recovery. At 100×30 and 28×6, Applying workflow details offered
approval and ignored both reject entry points. Confirmation published the
reviewed revision. The focused tests also cover Pending, other Applying, and
terminal states. The six review-conflict PTY cases passed again.
`MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` passed 743 tests.

## Shared WorkItem query slice (2026-11-27)

The candidate starts at Phase 1 commit `00b980511a9ba963260c4a2f4f76318101e49f90`.
The Phase 1 index exposes six canonical states across native and legacy WorkItems,
effective Project, direct parent, readiness, and revision. Native planning supplies
`planned_time.start`. The query applies five built-in views and the V1 filter, sort,
and group rules to the same index. [Query contract](../workitem-query.md)

On Linux AArch64, `smoke-work-query` checked ten frozen cases across local CLI,
daemon CLI and MCP at full JSON equality. Twenty PTYs returned the same ordered
UUIDs and group placement. Additional PTYs covered the 28×6 layout, an empty
result, and a disconnected daemon. The daemon passed a 32,360-byte page and
returned an explicit error with empty stdout above the page limit. The smoke
compared the temporary Vault trees and file digests and verified the empty
proposal queue. The systemd smoke and example Vault validation also passed.
[Fixture](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workitem-query/README.md) · [Executable smoke](../../xtask/src/smoke/work_query.rs)

The item 11 synthetic Vault yielded 32,500 WorkItems for timing. A release CLI
process with the OS file cache warm measured P95 591.938 ms over 20 samples.
Executing the same query in process against one installed snapshot measured
P95 7.129 ms over 100 samples, including compact serialization. Item 11's
launch-to-visible-Outline, input-response and cached-redraw measurements cover
different portions of the system. [Timing recipe](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/benchmarks/workitem-query/README.md)

## Persistent Saved Views (2026-11-27)

CLI and TUI share a checked per-home catalog of versioned WorkItem queries.
Custom IDs retain their identity across renames, edits, and restarts. Both
adapters run a saved definition against the selected Vault with the current
request clock or an explicitly frozen instant. The layout uses flat lists and
the existing single-level groups. [Saved Views contract](../workitem-query.md#saved-views)

On Linux AArch64, `cargo xtask check` passed 785 tests. The WorkItem query
smoke used actual local and Daemon-connected PTYs with both copies of the
mixed fixture. It checked stable UUID order and group placement, missing
estimates, a stale Project filter, the Shanghai midnight boundary, the
monochrome 28×6 picker, and configuration errors. In the conflict scenario,
a CLI rename won over an open TUI snapshot. Reopening accepted a new TUI
update, and both copies of the Vault retained their original file and
directory digests. [Report and logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/workitem-saved-views/report.md)

## WorkItem editing and text search (2026-11-27)

The CLI and TUI build the same text predicate over titles and individual
tags. The property form reads its initial values and revision from the
selected query row. CLI and TUI submit through the same Application command
and Vault writer. The writer checks the revision, validates the complete
candidate, and rejects unsupported fields. [WorkItem query and editing contract](../workitem-query.md#文字搜索)

On Linux AArch64, `cargo xtask check` passed 788 tests. Local and
Daemon-connected PTYs returned the same ordered UUIDs as the CLI and
exercised native and v1 edits, refreshed values after reopening, retained
drafts after a conflict at 28×6, and reported a disconnected Daemon.
[Report and logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/workitem-edit-search/report.md)

### Versioned Action Registry in Application, 2026-11-27

The Action Registry candidate builds on the ProposalService compatibility
baseline `97e0c14f66fe08206b5bbfea93d439b488809b56`. The compiler validates
typed ports and supported combinations of capabilities, effect, idempotency,
and execution class. Explicit Action versions use a v2 revision envelope with a
hashed manifest. The v1 publication identity and the existing Workflow DSL,
history records, and IPC remain compatible.

`WorkflowExecution` dispatches the validated descriptor to an Application
handler. `project.exists@1` and `text.concat@1` were added after the registry
migration, with no changes to the traversal or compiler in the extension
commit. Real CLI and Daemon execution produced revision
`88a816290a13381cada0292d6f3f25cdc4e4322a1f288fcb43df151ebe635953`.
The lookup emitted `exists: true` and the text action emitted the report
body. The smoke compared all five steps after restart and exercised a
second revision with a missing project. The publication regression replays
every prefix of the captured history. [Action execution fixture](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-action-registry/README.md)

The historical smoke resumed the same waiting run from both the
ProposalService baseline and the original `a429008` binaries. It matched
the historical revision, ordered trace, artifact, WorkUnit Evidence,
completion event, and pending proposal. The current Daemon rejected an
Action manifest with a mismatched contract and a valid outer digest.
[Published v1 history fixture](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-history/README.md)

Focused regressions covered typed input and output rejection, exact
revision-scoped script authorization, human approval for Agent-descended
Vault writes, and stale Worker attempt rejection. A SQLite trigger
interrupting the result commit after an actual Task write left zero
committed steps. Reopening the store recovered `OutcomeUnknown`, and
repeating the request preserved the same single Task.

Linux AArch64 verification passed `cargo xtask check` with
`MCBTODO_REQUIRE_SANDBOX=1` (760 tests), agent registry validation, example
Vault validation, and the full smoke with and without `--sandbox`.
The sandbox run used Bubblewrap 0.13.1 and Nushell 0.117.0. All write
scenarios used disposable homes and Vaults. Effect receipts and automated
reconciliation remain outside this slice.

### Recoverable Task creation, November 27, 2026

This candidate builds on the fixed Action Registry commit
`13efd99cb68ee502adc962ae4fe1e35ed3f34abd`. Explicit `task.create@2`
persists a run-, revision-, and node-bound EffectIntent and uses the
zero-based step position to distinguish logical instances. The stable
EffectId is also the Task UUID. Recovery requires matching Vault evidence
before it can commit an EffectReceipt and advance the run. The implicit and
explicit version 1 contracts retain their prior recovery behavior.

On Linux AArch64, `cargo xtask smoke-effect-receipts --bin-dir target/debug`
used the real CLI and a debug Daemon built with
`mcbtodo-daemon/effect-crash-test`. The Daemon aborted before and after the
intent commit, Task visibility and receipt commit. All six cases yielded
one Task and one receipt when resumed from the original workspace and
from a stopped-workspace backup restored into a fresh home. The two
windows between visibility and receipt commit reconciled the Task. A
committed receipt retained its original bytes across restart and restore.
Editing, deleting or moving the Task, editing the project before publication,
and occupying the destination while the stage still existed each yielded
`outcome_unknown` and preserved the manual change. The focused SQLite tests
also covered stale and duplicate attempts, rollback on receipt insert
failure, cancellation of pending recovery, and malformed receipt rejection.
[Crash fixture and commands](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-effect-receipts/README.md)

The default CLI, Daemon and Worker builds passed `cargo xtask agent validate`,
`MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` (762 tests), example Vault
validation, `cargo xtask smoke-action-registry --bin-dir target/debug`, and
`cargo xtask smoke --bin-dir target/debug` with and without `--sandbox`.
The sandbox smoke ran the actual Worker with Bubblewrap 0.13.1 and Nushell
0.117.0. The Task effect runs in the Daemon.

`cargo xtask smoke-workflow-history --bin-dir target/debug --baseline-bin-dir
<baseline-bin-dir>` passed using binaries at both the fixed Action Registry
commit and `a429008d03c11e425aaf3b9b6039a5a93baa5244`. Historical revision
`8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9`
preserved its run, ordered trace, artifact, WorkUnit Evidence, completion
and proposal. All write tests used disposable Vaults and homes.

The evidence covers Daemon process crashes on a local filesystem. The
Vault lock coordinates application writers, and the no-replace rename
protects an occupied destination. External editors can change the filesystem
between checks. A receipt records the publication observed by the Daemon
at that time. Power-loss testing and reconciliation of scripts, Agent
operations or other external effects remain outside this acceptance.

## WorkItem batch operations, structural moves, and recovery (2026-11-28)

CLI and TUI share `mcbtodo_application::work_item_batch` to bind 1–16 selected
UUIDs to their observed query page digest(s), revisions, parent links, and
effective Projects—supporting both single-page and cross-filter selections
without silently replacing an observed revision. In the TUI query workspace,
marks persist across filter switches with visible hidden-mark counts and
explicit `c` / `:work-batch clear` controls. Preview validates every target on
a read-only snapshot without acquiring the writer lock; confirmation
revalidates targets and guards under the existing Vault writer lock (via
additive Daemon IPC on the Linux default Vault, returning `Conflict` when
busy), rejects conflicts with zero writes, and otherwise publishes a valid
atomic-replacement prefix with per-UUID dispositions. Status transitions and
recovery reuse Phase 1 lifecycle and dependency rules, preserving UUID, links,
`workflow_revision`, recorded `evidence`, and Markdown body. [Batch and move contract](../workitem-query.md#批量操作结构移动与恢复)

On Linux AArch64, `cargo xtask check` passed 800 tests, including focused
Application (single-page and cross-filter), Vault prefix-failure/lock, and TUI
28×6 monochrome tests. Both external and Daemon-connected PTYs and CLI
subprocesses exercised single-page and cross-filter selection, visible hidden
counts and clearing, preview, cancellation, concurrent stale rejection (both
visible and hidden targets) with zero writes and fresh retry across mixed v1/v2
records, cycle/wrong-Project/archived rejections, subtree moves with descendant
inheritance, and recovery verified after reopening a fresh PTY.
[Report and logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/workitem-batch-move-recovery/report.md)

## Phase 3 Proposal command registry (2026-11-28)

The first registry slice migrates five Proposal commands from the Phase 2
joint acceptance baseline. Stable IDs, context checks and argument binding
are shared by shortcuts, Space, the F4 context menu and the command prompt.
Palette entry projection and anchor revalidation have tests. The queue and
session continue to own confirmation, review conflicts and publication.
The Linux AArch64 rerun covers standalone and Daemon-connected PTYs, compact
and high-contrast layouts, Unicode, unchanged Vault bytes on rejection and
exact workflow revision publication from Applying.
[Candidate and acceptance logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase3-command-registry/report.md)

## Phase 3 Modal Keymap and Command Hints (2026-11-29)

Built on the Proposal command registry baseline (`b443fb7`), this slice expands
shared registry dispatch across common TUI commands (app/navigation, views,
menus, creation, timer, and Outline native WorkItem lifecycle/Evidence), adds
layered `Normal`/`Select` modal keymaps with 1–8 stroke sequences, swaps,
context overrides, and conflict diagnostics, delivers §18 Normal Mode single-key
native WorkItem completion (`c` default, `C` custom via `[keys.normal.outline]`)
with observed-revision stale-screen rejection and repeat-press idempotency on
both local Vaults and isolated Daemons, preserves `Insert`/`Command`/form/
picker/confirmation local input ownership, projects dynamic Help and footers
from the active bindings, and ships the toggleable `F5` Command Palette
(`palette = true|false`) alongside `F4` Context actions. Legacy flat `[keys]`
configs remain readable and editable, with explicit conversion documented in
`README.md`. Verified on Linux AArch64 against commit `4dd4a68` with
`MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` (837 passed, 0 failed),
`cargo xtask smoke --sandbox`, and the 10-scenario repeatable PTY replay
covering local Vault and isolated Daemon stale-screen single-key rejection,
command swaps, remapping, full-keyboard workflows, Help consistency,
cancellation, proposal confirmation, Unicode text entry, `28×6` narrow layout,
high-contrast colors, and `NO_COLOR`.
[Candidate, PTY script, and acceptance logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase3-modal-keymap/report.md)

## Native WorkItem completion history (2026-11-28)

Direct and batch status writes use the same transition rules and atomic
Markdown replacement. The status and recorded transition share the content
revision. The batch approval binds the observed revisions, and the commit
receipt supplies the revision that includes the recorded time.

The `:work-item history` command reads the selected native item's recorded
entries from a Vault snapshot. The default Daemon serves them through an
additive IPC request. The existing Evidence panel and WorkUnit completion
journal retain their own contracts.

Versioned leading front matter comments preserve the v2 YAML schema and
travel with the Markdown in backup and restore. Older writers and external
edits can leave gaps in the recorded sequence. A legacy conversion carries
its existing completion journal through the migration and starts with an
empty native history. Phase 6 can attach event publication to the checked
transition and commit receipt. The Normal Mode completion binding and the
integrated Case 1 replay belong to the Modal Keymap handoff.

## Phase 3 joint TUI Workspace (2026-11-30)

Candidate `0dcac9eff4488a47141e91a16e48033d782588a1` passed Linux
AArch64 real-PTY replays for Calendar, Modal Keymap and the Tasks and Projects
panes. The ordinary task journey used one UUID from projectless capture
through deadline, scheduled time, single-key completion, Undo and history.
The replays exercised remapped Space hints, independent pane selections,
Unicode, high contrast, 28×6 layouts, and navigation with replies held.

On the deterministic 10,244-WorkItem Vault, the sampled input-to-visible P95
values stayed below 50 ms. The slowest sampled P95 was 21.132 ms for bounded
Tasks rows on first entry via Daemon. Complete Outline IPC took 54.410 ms P95.
The longest sampled ordinary render was 6.209 ms against 16.7 ms. The candidate
also passed default-parallel Vault and workspace tests, the example Vault,
sandbox, and Linux systemd user-service smoke. See the
[Phase 3 joint report](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase3-joint-acceptance/report.md) for the
fixed source, timing bounds, commands, and platform coverage.

## Workflow v2 typed system and `work.query@1` read adapter (2026-11-29)

On Linux AArch64 (`28d2b6ea9dcc652e2f8874c6dc9a2479b86f13da`, based on
`8518291289b79f4d3c6bf3c532b9f57cc331598a`), `mcbtodo-workflow::v2` adds
explicit v2 types (`Bool`, `I64`, `String`, `Uuid`, `Date`, `Instant`,
bounded `Duration`, `Option<T>`, `List<T>`, closed versioned
`Record<schema@version>`, `EntityRef<kind>`, and `ArtifactRef`), a
deterministic canonical codec rejecting invalid UTF-8, duplicate keys, unknown
fields, overflow, and depth/length/byte budgets, a strictly typed restricted
expression compiler/evaluator with explicit clock input, sensitive-field leak
checks, and step/memory budgets, and the `work.query@1` typed Action contract.
`mcbtodo-application::workflow_v2` provides the executable read-only
`work.query@1` adapter over Phase 2 `work_query::query_work_items`, enforcing
`WorkspaceRead` capability, fixed `as_of`/timezone, bounded pages (≤50 rows,
≤32 KiB), optional effective-Project narrowing, and `SnapshotReplay`
fingerprint checks without modifying Vault bytes.

`cargo xtask check` passed 844 workspace tests (0 failed, 0 ignored), example
Vault validation passed, and `smoke-workflow-history`, `smoke-action-registry`,
and `smoke-effect-receipts` (with `TMPDIR=/tmp`) all passed with exit 0,
confirming legacy v1 workflow, Action, approval, and Effect Intent/Receipt
gates remain intact. v2 DSL/IR publication, `workflow-versioned.sqlite3`, and
`ForEach`/`Join`/`Wait` runtime execution remain for the formal v2 publication
and execution task.
[Report, real outputs, and logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase5-workflow-typed-query/report.md)

## Phase 5 Workflow node acceptance baseline (2026-11-29)

At `bf93e4e0e41cbbe54a5d1aa60d657d3af39edf58`, the #64 offline acceptance run
verified seven distinct v1 product node types across eight versioned
contracts. It exercised real CLI and Daemon runs, Bash and Nushell in the
sandbox, the historical approval restart, and Effect Receipt recovery and
conflict handling. The `work.query@1` Application adapter produced the #61
typed results against a synthetic Vault. The CLI and Daemon rejected the v2
graph schema, leaving product publication, execution and independent v2
control behavior open for the joint candidate. The runner exited 0, with
workspace tests and the loopback relay test run in separate offline
environments. [Node matrix, runner and logs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase5-node-acceptance/report.md)
· [Joint-candidate checklist](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase5-node-acceptance/joint-candidate.md)

## Case 4 offline research workflow (2026-11-29)

The synthetic square-series fixture exercises the published Workflow through
the CLI, Daemon, sandbox Worker and offline Unix Agent. The acceptance
capture records the tested revision, raw traces, process exits and replay
results. [Fixture and joint-candidate replay](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-case4/README.md).
