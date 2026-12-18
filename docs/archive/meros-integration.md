# Meros integration

> **历史资料** · 以下保留归档时的原文及当时的规划。操作前请查阅[现行手册](../meros-integration.md)，其他历史资料见[目录](README.md)。

For the current implementation, use [Meros Runtime](meros-runtime.md).
The adapter now uses the published `meros 0.3` facade. Its `runtime` feature
supplies one bounded owner per graph service. The sections below preserve
the earlier registry experiments, constraints and fallback decisions.
Historical package versions, tests and release claims apply to their
recorded builds only.

## Stage 3 assessment

Assessment date: 2026-12-15. Scope: direct dependency feasibility and minimal
prototype validation for `meros-core`, pinned exactly as `=0.3.0` in the
3b-1 closure. Labels used below:

- **Verified**: executed in this worktree on Linux AArch64 (unless noted).
- **Not verified**: not executed or not covered by this run.
- **Inferred**: reasoned from source/API inspection rather than a run.

The adapter crate (`crates/meros-adapter`, package `mcbtodo-meros-adapter`)
is now wired into the production Daemon WorkUnit graph query path behind the
default-enabled optional `meros-graph` feature. Sections 1–6 are the dated
Stage 3 pre-integration assessment; section 7 records the production
integration architecture and verification. Vault Markdown remains the sole
authority; there is no write-back path from Meros.

## 1. Direct dependency feasibility

**Verified**

- `mcbtodo-meros-adapter` declares the workspace dependency
  `meros-core = "=0.3.0"` directly from crates.io; there is no path dependency
  on the Meros repository and no unpublished Meros crate is used. The exact
  pin is recorded in the workspace `Cargo.toml` with the upgrade-review
  comment.
- Normal dependencies of the adapter are `meros-core`, `serde`, `serde_json`
  and `sha2`. `mcbtodo-domain`, `mcbtodo-vault`, `chrono-tz` and `tempfile` are
  dev-dependencies used only by parity/constraint tests, so the adapter's
  runtime API does not depend on mcbtodo crates.
- `Cargo.lock` records `meros-core` 0.3.0 and all 15 transitive `meros-*`
  crates with `source = "registry+https://github.com/rust-lang/crates.io-index"`
  and a `checksum`. `cargo tree --locked -p mcbtodo-meros-adapter -e normal`
  resolves only registry crates (plus the workspace adapter root).
- The adapter builds, lints and passes its tests on Rust 1.100.0 and 1.100.1.
  All 16 `meros-*` packages declare `license = "MIT OR Apache-2.0"` and
  `rust-version = "1.88"`; the workspace MSRV remains 1.100 with no resolver
  conflict.
- Published `meros-*` `.crate` archives inspected on 2026-12-15 contain Cargo
  metadata, README/CHANGELOG and source/tests but no `LICENSE` or `NOTICE`
  file and no copyright header.

**License and notice conclusion**

- mcbtodo is distributed under Apache-2.0. A `MIT OR Apache-2.0` dependency can
  be used by taking the Apache-2.0 option; no MIT notice is required in that
  case. Under Apache-2.0, retain the Apache-2.0 license text (the root
  `LICENSE` already supplies it), preserve any upstream copyright or NOTICE
  text, and record third-party attribution in the release review.
- The inspected meros crates ship no NOTICE text or copyright header, so there
  is no upstream notice file to copy; however, the upstream crates also omit
  the license text from their archives. Before publishing or distributing
  binaries that actually link Meros, record a third-party dependency notice
  (package, version, license identifier, repository) and ask the upstream
  project to include license files. The current release binaries do not link
  the adapter because no app crate depends on it.
- No Meros source is copied into mcbtodo.

**Workspace, CI and publication impact**

- The new workspace member is publishable and follows the repository naming,
  Apache-2.0 metadata and per-crate `LICENSE` rules. `cargo xtask
  verify-crate-packages` covers it; `cargo package --list` includes `LICENSE`.
- `cargo package --workspace --exclude mcbtodo-xtask --locked` and
  `cargo publish --dry-run --workspace --locked --no-verify` now include the
  adapter. `distro/crates/publish.sh` lists it after `mcbtodo-vault`; its
  normal dependencies are external crates.io crates and its publishable
  dev-dependencies already exist in the workspace order.
- The 3b-1 version decision is an **exact pin**: `meros-core = "=0.3.0"` in
  the workspace dependency table. Any 0.3.x upgrade requires explicit review,
  updating `Cargo.lock`, and revisiting the third-party notice record; CI
  uses `--locked` so unrecorded lockfile or manifest drift fails. The
  repository's Dependabot review applies. The third-party attribution record
  is in [third-party notices](../third-party-notices.md).
- The application dependency graph is unchanged: `cargo tree` for `mcbtodo`,
  the Daemon, Worker, Vault, domain and application crates does not include
  Meros. Cross-platform compilation of the new adapter was not run.

## 2. Prototype A: read-only snapshot projection and graph queries

**Verified**

Code: `crates/meros-adapter/src/{snapshot,projection,graph}.rs`.

- The prototype reads and validates contract v1 snapshot directories
  (manifest contract/version, record shape, canonical UUIDs, global unique
  IDs, reference endpoints/kinds and snapshot digest) and stages all six
  entity kinds and five relation schemas into a fresh Meros in-memory `Store`
  inside one transaction. The external identity map keeps business UUIDs out
  of Meros payloads.
- On the fixture snapshot (`tests/fixtures/projection-vault` exported by
  `mcbtodo-vault::projection`), the generation holds 8 entities and 10
  relations. `work_unit_graph()` reads typed WorkUnits and `depends_on`
  relations through public Meros reads (`objects_of_type`, typed `get`,
  `involving_role`, `bindings_of`) and reproduces `TaskGraph` order, edges
  and blocked state.
- Parity tests (`tests/graph_parity.rs`) compare the adapter against
  `mcbtodo_domain::TaskGraph` for:
  - the real exported fixture snapshot and Vault-load graph;
  - empty, single-node, diamond, disconnected and shuffled input graphs;
  - completed/in-progress/cancelled prerequisite blocking semantics and
    unknown-ID `blocked` behavior;
  - duplicate unit and duplicate edge errors, including precedence over
    missing dependencies;
  - missing-dependency selection order (sorted unit, sorted prerequisite);
  - cycle selection of the first unresolved unit in sorted ID order;
  - dependency overrides (`build_with_dependencies`): valid replacement,
    removal, missing override target checked before duplicate units, duplicate
    override edge, missing override dependency and self-cycle;
  - transitive dependency/dependent reachability.
- `tests/snapshot_vectors.rs` verifies both valid vectors and all five invalid
  contract vectors report the documented diagnostic codes.
- Snapshot reads and graph queries do not modify the snapshot or Vault files.

**Semantics boundary**

Valid snapshots already exclude duplicate external UUIDs, dangling references
and cycles through the exporter's Vault validation. For candidate graphs that
bypass snapshot validation, the adapter must perform duplicate unit/edge,
missing dependency and override validation before/around Meros staging because
Meros relation instances have independent identities and schemas do not
enforce unique business keys or acyclicity. The deterministic topological
algorithm and cycle selection are still computed from the Meros relation
store.

## 3. Prototype B: candidate-state cross-object constraints

**Verified**

Code: `crates/meros-adapter/src/constraints.rs`, tests in
`tests/constraints.rs`.

- The candidate snapshot is staged in one Meros transaction. The adapter then
  reads Meros relations to check:
  - each WorkUnit has exactly one `project` and one `parent_task` relation;
  - the WorkUnit's project equals its parent Task's project;
  - the `depends_on` graph is acyclic and has no duplicate edge.
- On success the transaction commits and returns the staged store plus
  entity/relation counts. On failure it rolls back without partial state.
- Tests prove Meros per-instance schemas alone **accept**:
  - cross-project ownership mismatch;
  - a missing required project relation;
  - a dependency cycle;
  - duplicate parallel `depends_on` relation instances.
  The adapter's candidate checks reject all four with structured errors.
- Meros per-instance schema validation **rejects** a wrong target type
  (`MerosError::TypeMismatch`) at relation insertion time.
- A parallel test copies the fixture Vault and proves `Vault::load`
  (`Vault::build`) and `VaultStore::create_work_unit` reject the same
  cross-project mismatch as `anyhow`/`WriteError::InvalidDocument` text, not
  as Meros or adapter diagnostic codes.

**Gaps against existing Vault validation**

- `Vault::build` validates documents, existence/cross-object references,
  occurrence rules, reminder targets and the WorkUnit DAG together; write
  paths re-check subsets in `create_work_unit`, dependency updates,
  graph-batch staging and application graph previews, returning `anyhow`
  contexts, `WriteError` variants or `GraphError`. Meros has no equivalent
  domain/file/revision error mapping; an adapter translation layer would be
  required and file paths/line context would still need Vault.
- Meros schema multiplicity applies per relation instance, not per source
  entity: an entity may have zero relations.
- Meros schemas cannot express equality between two relation targets, union
  role targets, uniqueness of parallel relation instances or acyclicity.
  `declare_algebra(Transitive)` is an annotation/derivation mechanism, not a
  cycle validator.
- Vault has no single global transaction (per-document atomic publication plus
  lock/journal recovery). Replacing it with a Meros transaction would be a
  large persistence refactor with no current requirement.
- Indicative timings from `cargo run --locked -p mcbtodo-meros-adapter
  --example probe` (Debug profile, in-memory Store, Linux AArch64):
  - fixture: Vault load 1.641 ms, export 9.729 ms, adapter import 0.075 ms,
    Meros graph query 0.008 ms, candidate constraints 0.090 ms;
  - synthetic 1000-unit chain: domain `TaskGraph::build` 4.414 ms, adapter
    projection import 20.761 ms, Meros graph query 8.065 ms, candidate
    constraints including ownership checks 92.303 ms.
  Release-optimized and persistent-backend timings were not measured.

## 4. Adapter ownership and staged duplication plan

**Recommendation (inferred from verified scope and source inspection)**

- Current home: in-repository `crates/meros-adapter` as
  `mcbtodo-meros-adapter`. It follows the `mcbtodo-` naming and publishable
  metadata rules, keeps production dependencies independent of mcbtodo crates,
  and keeps parity tests beside the adapter. An external repository adds a
  release/version cycle; a Meros-ecosystem crate would invert ownership and
  depend on Meros release coordination before the API is stable. Move it out
  only if independent consumers require a separate release cadence.
- It can be published as a crate, but publication should be gated on API
  stabilization and the remaining notice/upstream license review. The 3b-1
  exact version pin and third-party notice record are already in place. Until
  then it remains an experimental workspace member not depended on by the apps.

**Existing logic inventory and staged plan**

| Existing logic | Current role | Stage 3b decision | Verification |
| --- | --- | --- | --- |
| `crates/domain/src/graph.rs` `TaskGraph`/`GraphError`, exported from `crates/domain/src/lib.rs` | Authoritative DAG construction, deterministic order, cycle error, blocked state | Keep. Do not replace or remove; adapter mirrors semantics only. | Parity matrix in `tests/graph_parity.rs`; public API diff must stay empty. |
| `crates/vault/src/lib.rs` `Vault::build` validation | Whole-document, reference, occurrence, reminder and DAG validation on load | Keep. Meros cannot express all cross-object rules or Vault file/revision diagnostics. | Invalid fixture tests and existing Vault tests; adapter constraint tests show gaps. |
| `crates/vault/src/persistence.rs` write checks, `persistence/graph_batch.rs`, `crates/application/src/graph_diff.rs` candidate DAG checks | Revision-bound write validation and preview | Keep. Do not route writes through Meros; any future shared check stays behind Vault/application. | Existing write tests; optional parity tests only. |
| `crates/vault/src/projection.rs` exporter | Produces contract v1 snapshot from validated Vault | Keep. Adapter only consumes snapshots; no new Meros dependency in Vault. | Export tests, adapter consumes fixture export. |
| `crates/meros-adapter/src/snapshot.rs` prototype parser | Consumer-side contract validation subset | Keep experimental; if promoted, align validation coverage with schema/vectors rather than duplicating exporter logic at runtime. | Contract vectors and digest tests. |
| `crates/ports` and `crates/execution` depending on `mcbtodo-workflow` (including `Scalar` re-export) | Existing cross-layer dependency noted in prior assessment | Out of scope for Meros stage 3; keep unchanged and track separately. | Manifest inspection only. |

Proposed phases:

1. **Phase 3b-1 (observe only) — completed**:
   - [x] Adapter is not depended on by any application/production crate or
         production path; only repository tests and workspace policy cover it.
   - [x] `meros-core` exact-pinned to `=0.3.0` in workspace `Cargo.toml` with
         comment; `Cargo.lock` stays on 0.3.0; CI uses `--locked`.
   - [x] Third-party notice record `docs/third-party-notices.md` added and
         linked from `docs/README.md` and `docs/licensing.md`; root `LICENSE`
         unchanged.
   - [x] CI Linux 1.100 job explicitly runs adapter tests and the dependency
         boundary guard; workspace `cargo xtask check`, package validation,
         `verify-crate-packages` and publish dry-run include the crate.
   - [x] `distro/crates/publish.sh` includes `mcbtodo-meros-adapter` after
         `mcbtodo-vault`.
   - [x] Guard test `xtask/tests/dependency_boundary.rs` checks normal
         dependency allowlist/registry source, no production dependency on the
         adapter, and all `meros-*` lock entries from crates.io with checksums,
         plus negative fixture assertions.
   Acceptance: `cargo tree` registry evidence, adapter tests, workspace check,
   `cargo package --list`, `cargo publish --dry-run`, no public API change in
   existing crates.
   Verified on 2026-12-15 with Rust 1.100.0 Linux AArch64:
   `cargo fmt --all -- --check`; `cargo clippy --locked --workspace
   --all-targets -- -D warnings`; `cargo test --locked -p mcbtodo-meros-adapter`
   (16 passed); `cargo test --locked -p mcbtodo-xtask` (20 passed, including 3
   dependency-boundary guard tests); `cargo test --locked --workspace` (776
   passed, 0 failed); `cargo check --locked --workspace --all-targets`;
   `cargo xtask check`; `cargo xtask verify-crate-packages` (17 publishable
   crates); `cargo package --list --locked -p mcbtodo-meros-adapter`; and
   `cargo publish --dry-run --locked --no-verify --allow-dirty -p
   mcbtodo-meros-adapter`. Production package trees (`mcbtodo`,
   `mcbtodo-daemon`, `mcbtodo-worker`, `mcbtodo-vault`, `mcbtodo-domain`,
   `mcbtodo-application`, `mcbtodo-execution`, `mcbtodo-ports`) contain zero
   Meros dependencies, and `Cargo.lock` is unchanged by the exact-pin edit
   (`meros-core` 0.3.0 with the existing crates.io checksum).
2. **Phase 3b-2 (optional read-only projection)**: only after a concrete
   consumer (e.g. a read-only graph query cache) is approved, add generation
   switch/tombstone lifecycle from the phase 2 prototype in the adapter crate,
   behind an explicit opt-in, never as a Vault write validator. Acceptance:
   fixture parity, generation/atomic switch tests, thread-ownership design
   because `Store` is not `Sync`.
3. **Phase 3b-3 (constraint reuse)**: only if meros-core gains declarative
   cross-object constraints, per-source cardinality, acyclicity or union role
   targets and a `Sync` store; otherwise keep the adapter-side checks and do
   not make Meros authoritative. Deprecation/deletion of `TaskGraph` or Vault
   validation is **not recommended** without a parity matrix, public API
   change list and benchmark evidence.

## 5. API gaps observed

- **Non-`Sync` Store**: `meros-store-memory 0.3.0` `Store` holds
  `RefCell<ResolutionCache>` and `RefCell<BTreeSet<ObjectId>>`, so a shared
  store cannot be shared across threads without an external lock or owning
  thread. No core change was made.
- **No union `RoleTarget`**: `RoleTarget` supports `Any`, one data type key,
  scope/relation types; `project` and `target` relations therefore use `Any`
  for the union side, leaving source/target-kind validation to the adapter.
- **Per-instance multiplicity only**: schemas cannot require every entity to
  have a relation, cannot compare targets across relations, and cannot
  enforce foreign-key ownership equality.
- **No uniqueness/acyclicity schema constraint**: duplicate relation instances
  and dependency cycles are accepted by Meros; adapter logic must detect them.
- **Error mapping**: `MerosError` carries `ObjectId`-centric variants without
  Vault file path, revision or domain `GraphError`/`WriteError` codes; adapter
  codes are not equivalent to existing Vault diagnostics.
- **Unpublished Meros ecosystem crates**: `meros-conformance` and the Meros
  facade are not published; the adapter depends only on published
  `meros-core = "=0.3.0"` and its published transitive crates.
- **Upstream packaging**: published Meros `.crate` archives omit license text
  and NOTICE files despite the dual-license Cargo metadata.

## 6. Decision and remaining verification

**Conditional recommendation**

- Direct dependency on crates.io `meros-core = "=0.3.0"` is technically
  feasible for an isolated adapter crate (build, MSRV, lockfile registry
  integrity, package gates and dual-license compatibility all verified).
- **No-go for replacing** `TaskGraph`/`Vault::build`/write-path validation with
  Meros in phase 3b. Meros lacks the cross-object constraints, acyclicity
  enforcement, `Sync` sharing and domain diagnostics required by the current
  authority path; the adapter would still implement the graph and validation
  logic itself.
- **Conditional go for an experimental read-only adapter crate** in the
  workspace, not wired into production, provided a concrete consumer exists,
  the 0.3.x version policy is decided, third-party notice/license review is
  recorded and `Store` ownership across threads is designed explicitly.

**Not verified**

- Native macOS/Windows builds and cross-target checks for the new crate.
- CI remote runners, sandbox smoke and systemd smoke; only local checks were
  run.
- Exact Rust 1.100.0 was used for the adapter test run, but not full sandbox
  smoke or release binary packaging with Rust 1.100.0.
- Release-optimized timings/persistent Meros backend performance; probe
  numbers are Debug in-memory indications only.
- A real crates.io upload/publish dry-run at the repository level was not
  performed as part of publication; only local package verification was run.
- Phase 2 prototype branch was inspected read-only for API precedent, not
  re-executed in this worktree.


## 7. Production WorkUnit graph integration (2026-12-17)

### Process-local graph

The Daemon routes `Request::WorkUnitGraph` through
[`MerosWorkUnitGraph::new`](../../crates/application/src/meros_graph.rs).
One thread owns the non-`Sync` [live store](../../crates/meros-adapter/src/live.rs)
and graph cache. IPC business commands and workflow `task.create` use the
same [Vault session](../../crates/vault/src/session.rs) through
`Runtime::commands`. Their durable publications can be matched by exact path
and revision. Other processes, direct CLI writes and unmatched changes are
external to this session. A successful publication may cover several UUIDs.
Counts include intermediate observations. The batch carries one final change
per UUID and the matching immutable Vault.

Independent reads check root, Vault identity, timezone, coverage and Markdown
bytes. A previous observation plus the synced revisions must match an entire
new scan. Otherwise capture needs two agreeing observations. Source changes,
invalid observations and revision gaps invalidate incremental use. The
writer lock precedes the session mutex. The first default-timezone `Views` request
activates shared projections. The watcher can then provide path hints to
the same worker. Successful writes provide parsed documents after sync.
One typed observation feeds the graph, calendar, reminders and outline.
The picker uses outline rows. The daemon keeps its previous reminder
definitions if validation fails.

The [application worker](../../crates/application/src/meros_graph/live.rs)
uses the source revision as its base. A generation advances only when the
live dependency projection changes. Titles come from the same Vault view.
A deadline, priority or body edit can advance the source revision while
leaving the Meros generation unchanged. The adapter updates statuses or sets
of direct edges transactionally, with explicit removals. Changed completion
flags invalidate direct dependents once per batch. After an edge edit, the worker checks the validated
Vault order. Stable positions permit a local read of the changed Meros
relations and updates to the corresponding reverse lists. A changed membership or order now moves surviving rows by UUID.
The worker checks affected relations, retains the validated order and emits
explicit removals, insertions and replacements. A changed calendar window
is still sent in full. Individual graph requests return all nodes.
The daemon retains one transition for multiple readers. A gap requires
a complete response. See [publication, recovery and structural updates](../vault-plans.md),
[the four-way measurements](vault-views.md) and the
[earlier graph measurements](vault-stages.md).

### Exchange and failure handling

- Exports, single-shot `VaultQueries::work_unit_graph()` and the explicit
  `MerosWorkUnitGraph::snapshot()` comparison use the
  [projection v1 contract](../contracts/mcbtodo-projection-v1.md).
  `CapturedProjection` pairs one checked Vault with its canonical bytes.
  `ProjectionConsumer` retains the external identity directory, tombstones
  and validated record digests for complete snapshots. The live graph only
  indexes WorkUnit UUIDs, statuses and direct edges within its owning session.
- `meros-graph` defaults on for application, daemon and CLI. Builds with
  default features disabled use the domain graph. Missing identity or an
  unavailable adapter can use a fresh Vault query. Invalid input, lock errors
  and unstable capture propagate. A failed live update discards the graph
  generation. Subsequent use starts with a full build.
- Vault owns writes, revision checks, the DAG and completion facts.
  Meros IDs never enter Markdown, IPC or workflow definitions. The in-memory
  store has no persistent cache, event delivery or write-back role. The
  December 17 build used the registry `meros-core 0.3.0`. The independent
  Meros projection prototype continues to check the exchange contract.

### Earlier M1 and M2 checks (2026-12-17, Linux AArch64, Rust 1.100.1)

All commands were run from the integration worktree after M1 and M2:

- `cargo fmt --all -- --check`: clean.
- `cargo clippy --locked --workspace --all-targets -- -D warnings`: clean
  (default feature on), and `cargo clippy --locked --workspace --all-targets
  --no-default-features -- -D warnings`: clean (feature off).
- `cargo test --locked --workspace`: all suites passed (802 passing test
  results across unit/integration/doctest targets, 0 failed), including the
  new adapter lifecycle suite (5 tests) and application graph integration tests
  (5 tests with `meros-graph`).
- `cargo test --locked --workspace --no-default-features`: all suites passed
  (798 passing test results, 0 failed); the application feature-off graph
  test ran the Vault fallback path. The adapter crate is still a workspace
  member and its tests still run in that command.
- Targeted feature-off checks: `cargo test --locked -p mcbtodo-application
  --no-default-features --test meros_graph` (1 passed) and `cargo test --locked
  -p mcbtodo-daemon --no-default-features
  graph_query_uses_the_long_lived_meros_service_when_vault_id_is_initialized`
  (passed via the Vault fallback path).
- `cargo test --locked -p mcbtodo-meros-adapter`: 31 passed (9 constraints, 5
  graph parity, 5 lifecycle, 12 snapshot vectors).
- `cargo test --locked -p mcbtodo-xtask --test dependency_boundary`: 3 passed.
- `cargo xtask check`: passed (format, clippy, workspace tests).
- `cargo xtask verify-crate-packages`: verified Apache-2.0 metadata and
  `LICENSE` archive entries for 17 publishable crates.
- `cargo publish --dry-run --locked --no-verify --allow-dirty -p
  mcbtodo-meros-adapter`: packaged 19 files and completed the upload dry run.
  Dry-run for `mcbtodo-application` / `mcbtodo-daemon` is blocked by release
  ordering because `mcbtodo-meros-adapter` is not yet published on crates.io
  (and the existing `0.1.0` version already exists); this is a publication
  sequencing gate, not a local build/test failure.
- `cargo tree --locked -p mcbtodo-daemon --no-default-features` and the same
  for `mcbtodo` / `mcbtodo-tui` contain no `meros-core` or adapter dependency;
  default `mcbtodo-daemon` and `mcbtodo` trees contain
  `mcbtodo-meros-adapter` and `meros-core` 0.3.0.
- `Cargo.lock` still has 16 `meros-*` packages from crates.io with checksums
  and `meros-core` exactly 0.3.0; the only lockfile change is the workspace
  application crate depending on the local adapter.

Not verified for this change: native macOS/Windows compilation of the new
feature, remote CI runners, release binary smoke tests, systemd/sandbox smoke,
and persistent JSON/CSR projection recovery (explicitly M3). Measurements in
earlier sections are dated Stage 3 observations and are not re-claimed as M2
performance.
