# Meros Stage 3 Integration Assessment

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
  is in [third-party notices](third-party-notices.md).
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

### Architecture and cut point

- The only production cut point is the Daemon WorkUnit graph read path:
  `Request::WorkUnitGraph` → `Server::work_unit_graph_response()` →
  `MerosWorkUnitGraph::query()` (or `VaultQueries::work_unit_graph()` for
  non-Daemon callers) → `CapturedProjection` → `mcbtodo-meros-adapter` →
  `meros-core` relation reads → owned `WorkUnitGraphNode` DTOs. IPC structures,
  TUI/GUI shapes and Markdown formats are unchanged.
- `mcbtodo-vault` adds `CapturedProjection` and `capture_projection(root,
  timezone)` (plus `capture_projection_at` for deterministic observation
  time). One verified Vault read produces both the loaded `Vault` view and the
  canonical projection bytes; `export_projection` reuses the same capture and
  then serializes files, preserving existing snapshot bytes. Callers never
  combine a Vault view from one read with projection data from another.
- `mcbtodo-application` depends optionally on `mcbtodo-meros-adapter` behind
  the `meros-graph` feature. `VaultQueries::work_unit_graph()` uses a
  single-shot temporary in-memory Meros Store for request-scoped application
  callers. The Daemon holds a long-lived `MerosWorkUnitGraph` service that
  starts a single owner thread; the thread owns `ProjectionConsumer` (a
  non-`Sync` `BoundStore` plus identity directory) and returns only owned
  `WorkUnitGraph`/`WorkUnitGraphQuery` values across the channel.

### Feature switch and fallback

- `meros-graph` is default-enabled on `mcbtodo-application`, `mcbtodo-daemon`
  and `mcbtodo` (the application dependency is declared with
  `default-features = false` in those crates so disabling works). `client` and
  `tui` depend on the application crate without the feature. Disabling with
  `cargo ... --no-default-features` compiles and uses the original
  `Vault::task_graph()`/`project_work_unit_graph()` implementation.
- An uninitialized Vault (missing `.mcbtodo-vault.json`, diagnostic
  `missing_vault_id`), a capture/adapter/query failure, or an unavailable owner
  thread falls back to the original Vault path without returning an error for
  missing identity. A failed incremental update discards the old generation
  from the service's active cache and performs a full rebuild in a fresh
  `ProjectionConsumer` from the same validated snapshot; if that rebuild fails,
  the query falls back to the freshly loaded Vault implementation. Stale or
  cross-generation cache data is never used for the current graph decision.
- Before returning a Meros graph, the application checks that the consumer's
  vault id and record-content digest match the captured projection and that
  the WorkUnit set/statuses agree with the captured Vault view.

### Identity and authority boundary

- Vault Markdown remains the sole authority for business data; Meros is a
  read-only derived cache with no write-back path. `TaskGraph` and Vault write
  validation remain in use for writes and are not deleted or replaced.
- Business UUIDs remain the external identity: `ExternalKey { vault_id, kind,
  business_id }` maps to `DirectoryEntry { store_id, object_id, generation,
  snapshot_id, record_digest }`. Meros `StoreId`/`ObjectId` never enter
  Markdown, IPC or workflow configuration. Incremental updates preserve the
  `ObjectId` of unchanged entities; full rebuilds may allocate new ids. A
  removed business key is moved to tombstones; reappearing removes its
  tombstone. Consumers reject a different `vault_id`, and the Daemon service
  resets its projection when the Vault root or vault identity changes.
- Change detection compares the canonical record-content digest from the
  capture, not only `snapshot_id` (which also includes `observed_at`). A
  title-only or timestamp-only change reuses the existing store generation
  while titles come from the fresh captured Vault view; relation/status/data
  changes apply one transactional incremental update and advance generation.

### L2 absorption in the existing adapter crate

- The final adapter source files are `snapshot.rs`, `model.rs`, `projection.rs`,
  `identity.rs`, `graph.rs`, `state.rs`, `constraints.rs`, `error.rs` (plus the
  crate entry `lib.rs` and the reusable `atomic.rs` helper module).
  `snapshot.rs` remains the single contract validator (merged with the L2
  contract validation role); `model.rs` keeps one payload/schema registration
  and type-key list, generic over `Store`/`BoundStore`; `identity.rs` carries
  external keys, directory entries, tombstones and external references;
  `projection.rs` keeps `ProjectionIndex` and adds `ProjectionConsumer` with
  full build, idempotent replay, transactional incremental update, rollback on
  failure, generation metadata and graph query; `state.rs` is exported by
  `lib.rs` and currently holds only in-memory read-only generation/state
  metadata (`GenerationSummary`, `ImportOutcome`) for the consumer. JSON/CSR
  state persistence and recovery, durable projection caches and cross-process
  state directories are explicitly M3 and are not implemented in `state.rs`
  or elsewhere in M2; M2 does not persist the store. `atomic.rs` retains
  reusable temp/sync/rename/backup file helpers for future persistence. No new
  crate or third-party dependency was added.
- Meros `tools/projection-prototype` remains the independent conformance
  validation consumer for the projection contract; `mcbtodo`'s
  `crates/meros-adapter` is the actual product integration implementation
  embedded in the workspace.

### Non-goals and limitations

- Not in scope / not done: M3 JSON/CSR persistent projection cache, Vault write
  authority migration, Meros Core changes, switching to the repository Meros
  facade, version upgrade from `meros-core = "=0.3.0"`, task execution/scheduler
  migration, new intermediate crate, and deleting `TaskGraph`.
- The Daemon still captures the Vault once per graph query to detect changes
  and obtain titles; only the Meros Store/generation is reused rather than
  rebuilt. Incremental updates are valued for identity and transaction
  consistency, not a promise of being faster than full build in every case.
- Projection data does not include WorkUnit titles (contract v1), so titles
  always come from the same captured Vault observation paired with the Meros
  relation data.

### Verified scope (2026-12-17, Linux AArch64, Rust 1.100.1)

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
