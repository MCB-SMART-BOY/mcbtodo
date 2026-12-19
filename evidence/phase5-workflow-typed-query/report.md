# Phase 5 Workflow v2 Typed System & Real `work.query@1` Adapter Evidence

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query)。当前复测见[工程手册](../../docs/engineering.md)。

November 29, 2026 (Asia/Shanghai). Linux AArch64 (`Linux 7.3.6-10-omarchy aarch64`), `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `cargo 1.100.0 (3acc79c0c 2026-11-05)`.
Baseline commit: `8518291289b79f4d3c6bf3c532b9f57cc331598a` (Runtime preflight).
Verified code commit SHA: `28d2b6ea9dcc652e2f8874c6dc9a2479b86f13da` on branch `MCB-SMART-BOY/phase5-workflow-typed-query` (under `#61`, prepared for absorption by `task_43ff5085a901`).

## A. Completed Work

1. **Explicit Workflow v2 Type System & Closed Schemas (`crates/workflow/src/v2/types.rs`)**
   - Implemented explicit v2 type algebra (`Type`, `Value`, `V2_TYPE_SYSTEM_VERSION = 1`): `Bool`, `I64`, `String`, `Uuid`, `Date`, `Instant`, `Duration` (`DurationValue` bounded to `±3_155_760_000_000 ms`), `Option<T>`, `List<T>`, closed versioned `Record<schema@version>`, `EntityRef<EntityKind>` (carrying UUID, kind, and optional observed 64-hex SHA-256 source revision), and `ArtifactRef` (carrying 64-hex SHA-256 digest, MIME media type, and bounded byte size ≤ 8 MiB).
   - Implemented `SchemaRegistry` with acyclic schema validation, schema-closure SHA-256 digests (`type_closure_digest`), and built-in closed schemas aligned with `#16`: `WorkQuery@1`, `Deadline@1`, `WorkItemRow@1`, `SnapshotRef@1`, `QueryPage@1`, and `Assessment@1`.
   - Enforced `ValueBudget` (`max_depth`, `max_list_len`, `max_record_fields`, `max_string_bytes`, `max_encoded_bytes`, `max_nodes`) and strict distinction between `Option::None`, empty `List` (`[]`), and missing required record fields.

2. **Deterministic Canonical Codec (`crates/workflow/src/v2/codec.rs`)**
   - Implemented `encode_canonical`, `canonical_digest`, and `decode_canonical` (`V2_CODEC_VERSION = 1`) with explicit `"kind"` tags, deterministic sorted record field order, and preserved list order.
   - Strict decoding enforces byte budget before parsing, valid UTF-8, duplicate-key rejection at every JSON object level (outer envelope and nested record `fields`), unknown-field rejection, integer overflow and floating-point rejection, canonical lowercase hyphenated UUID / `YYYY-MM-DD` / UTC RFC 3339 `Z` validation, trailing-data rejection, and bounded recursion depth/node/list/string limits.

3. **Restricted Pure Expression Engine (`crates/workflow/src/v2/expr.rs`)**
   - Implemented AST, static typechecker (`compile_expr`), and bounded evaluator (`evaluate_expr`, `V2_EXPR_SEMANTICS_VERSION = 1`) operating strictly on explicit inputs (including explicit clock `as_of: Instant`, with zero wall-clock or I/O access).
   - Supports closed `Record` / `EntityRef` / `ArtifactRef` field reads, `Option` matching (`IsSome`, `IsNone`, `MatchOption`, `Coalesce`), boolean logic (`Not`, `And`, `Or`, `If`), strict no-coercion comparisons (`Eq`, `Ne`, `Lt`, `Le`, `Gt`, `Ge`), bounded list operations (`Len`, `IsEmpty`, `Any`, `All`, `Count`, `Filter`, `Map`, `SumI64` with overflow check), constructors (`Some`, `None`, `Record`, `List`), `Concat`, `Contains`, and explicit conversions (`I64ToString`, `UuidToString`).
   - Compile-time checks reject unknown variables/fields, missing required record fields, implicit coercions, mismatched branch types, AST depth/node budgets, and sensitive-field leakage (`CompileOptions::allow_sensitive_output = false` by default). Evaluation enforces explicit runtime input matching, `max_steps`, and `max_memory_bytes`.

4. **Executable Read-Only `work.query@1` Adapter (`crates/workflow/src/v2/action.rs`, `crates/application/src/workflow_v2.rs`)**
   - Registered `work.query@1` (`mcbtodo.builtin.work.query.v1`) in `V2ActionRegistry` with `V2ActionCapability::WorkspaceRead`, `V2ActionEffect::WorkspaceRead`, `V2ActionIdempotency::SnapshotReplay`, `V2ActionExecutionClass::HostRead`, `max_items = 50`, and `max_page_bytes = 32 KiB`, leaving `crate::action` (v1 contracts & digests) completely untouched.
   - Implemented `execute_work_query_v1` / `execute_v2_read_action` delegating strictly to Phase 2 `mcbtodo_application::work_query::query_work_items` against a single validated read-only `Vault` snapshot (`V2ReadContext`), validating capability grants, fixed `as_of` and matching IANA `timezone`, optional effective-Project narrowing (`ValidatedQuery::into_workflow_query`), bounded limit `1..=50`, flat list invariant (rejects `group_by`), Phase 2 `32 KiB` page ceiling, and optional `SnapshotReplay` `vault_fingerprint`.
   - Projects minimal authorized fields into `Record<QueryPage@1>` (`rows: List<Record<WorkItemRow@1>>`, `as_of`, `timezone`, `has_more`, `snapshot_ref: Record<SnapshotRef@1>`), preserving UUID, observed source revision SHA-256, effective Project inheritance, direct parent, `readiness` and `blocked_by` refs, and `Deadline@1` pure-Date vs `ZonedMoment` DateTime semantics while excluding Markdown bodies and host paths.

## B. Portable Integration Seams for `task_43ff5085a901`

| Boundary | Crate / Symbol | Contract for v2 Publication & Execution |
| --- | --- | --- |
| Type & schema registry | `mcbtodo_workflow::v2::{Type, Value, SchemaId, SchemaRegistry, ValueBudget}` | Closed versioned schemas with `SchemaRegistry::type_closure_digest` for locking schema versions inside v2 publication envelopes. |
| Canonical value bytes | `mcbtodo_workflow::v2::{encode_canonical, decode_canonical, canonical_digest, V2_CODEC_VERSION}` | Deterministic UTF-8 bytes & SHA-256 digests for persisted instance inputs, outputs, `QueryPage@1` snapshots, and `NodeInstanceId` / `Attempt` digests. |
| Pure expressions | `mcbtodo_workflow::v2::{Expr, TypedExpr, TypeEnv, EvalEnv, ExprBudget, CompileOptions, compile_expr, evaluate_expr}` | Compile-time IR validation and bounded pure evaluation (e.g., `ForEach` `classify(row) -> Record<Assessment@1>`, `Condition` predicates) with explicit clock input. |
| Action registry & binding | `mcbtodo_workflow::v2::{V2ActionRegistry, V2ActionDescriptor, V2ActionBinding, V2ActionOutput}` | `descriptor.binding(&schemas)` yields canonical `V2ActionBinding` + `descriptor_digest` for v2 manifest locking; `validate_inputs` / `finalize_outputs` enforce instance port contracts. |
| Host read dispatch | `mcbtodo_application::workflow_v2::{V2ReadContext, execute_v2_read_action, execute_work_query_v1, vault_work_item_fingerprint}` | Exact-contract host dispatch over a validated read-only `&Vault` snapshot with capability gate and `expected_vault_fingerprint` guard for `SnapshotReplay` retries. |
| Legacy v1 boundary | `mcbtodo_workflow::{action, compile, definition, publication, traverse}` & `mcbtodo_application::workflow_execution` | Unmodified; v1 implicit/explicit revisions, approval tokens, and `task.create@2` Effect Intent/Receipt crash recovery remain byte-compatible. |

## C. Real `work.query@1` Verification Outputs & Byte Digests

Executed against an isolated synthetic temporary Vault (`Asia/Shanghai`, fixed `as_of = 2026-11-24T15:30:00Z`) containing two Projects, mixed native v2 WorkItems (blocked with prerequisite, ready, identical-deadline/priority UUID tie-break pair, child inheriting Project with `ZonedMoment` timed deadline, independent timed item), and a legacy v1 Task, plus a read-only cross-check on `tests/fixtures/workitem-query/vault`:

- **Synthetic Vault snapshot fingerprint** (`vault_work_item_fingerprint`, path-free):
  `373a7565897188eb855ba9cfbaadd8a8fe43ace84a9246d520d3a3d217992e11`
- **Narrowed `overdue` on Alpha Project (`51000000-0000-4000-8000-000000000001`, 5 rows, `has_more = false`)**:
  - Public Phase 2 `QueryPage` JSON ([overdue-alpha-public.json](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/overdue-alpha-public.json)): `2433` bytes, SHA-256 `3d9bf0726b7798fa41061933c556f927e30cd908b2efce8f89524a90059b9bbb` (matches `snapshot_ref.page_digest` identically).
  - Canonical v2 `Record<QueryPage@1>` ([overdue-alpha-v2-canonical.json](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/overdue-alpha-v2-canonical.json)): `6777` bytes, SHA-256 `0a3ab36e541f83c7a4dc403e9b203073616ef74a8bc6c9bb7dfac37257bab19c`.
  - Canonical input digest (`snapshot_ref.query_digest`): `80c5ab324ae1ca557c286e7370fdf0916eeaa8c44de153dad24c0d9b79419fc8`.
  - Verified row order & source revisions (including UUID ascending tie-break on `2026-11-22` / `high` priority):
    1. `52000000-0000-4000-8000-000000000002` (`native`, `blocked` by `...0009`, `2026-11-20` pure date, rev `c7b1f34c06467733a37dcf5cd138cca20414002a7679bc1dcabb6d313d198036`)
    2. `52000000-0000-4000-8000-000000000005` (`native`, `ready`, `2026-11-22` tie-break lower UUID, rev `c551fa2df777b0494226e54fa4f9801a3046b6a4bcf600143ad620dfead8b2fd`)
    3. `52000000-0000-4000-8000-00000000000b` (`native`, `ready`, `2026-11-22` tie-break higher UUID, rev `d8575cedf1b765e228c175426e81fb1e42f62eb0642e1151a78a2c9d409257a9`)
    4. `52000000-0000-4000-8000-00000000000e` (`legacy_task`, `ready`, `2026-11-23`, rev `87c71c3cc8e81ab467f77c307d33df52f5568b364aaf94dc775e3bd97a184e3b`)
    5. `52000000-0000-4000-8000-00000000000d` (`native`, `ready`, inherited `PROJ_A` via parent `...0009`, `date_time` `2026-11-24T14:00:00Z` / `Asia/Shanghai`, rev `a9e82849bee08966237052c96d26a1a431fb64469b4fd6d0306947d21d229f00`)
- **Bounded partial page (`limit = 2`, `has_more = true`)**:
  - Canonical v2 `QueryPage@1` SHA-256: `aa289ee5ac743b658fb0d4e3827888c6bcc76803b2ae48a14a99ef650700cf83`, exact prefix of top 2 rows matching public `query_work_items`.
- **No-match page (missing Project `51000000-0000-4000-8000-ffffffffffff`, `rows = []`, `has_more = false`)**:
  - Canonical v2 `QueryPage@1`: `706` bytes, SHA-256 `4b7dab55db869e8912c8334232d54fd7afec9b723e33ef15abb6a7bc678ebe22`, exact parity with public `query_work_items` (0 groups).
- **Pure v2 `Map` classification over returned `QueryPage@1.rows`**:
  - Evaluated `classify(row) -> Record<Assessment@1>` via `compile_expr` + `evaluate_expr`; verified `blocked` row yields `blocker_count = 1`, `recommendation = "resolve_prerequisites"`, and `ready` row yields `blocker_count = 0`, `recommendation = "execute_now"`.
- **Vault byte preservation**:
  - Recursive SHA-256 file inventories before and after all read executions matched identically for both the temporary synthetic Vault and `tests/fixtures/workitem-query/vault`.

## D. Per-Command Validation Results & Exit Codes

All artifact hashes are recorded in [logs.sha256](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/logs.sha256).

| # | Command | Exit | Key Result | Log |
| --- | --- | --- | --- | --- |
| 1 | `cargo xtask check` | `0` | `agent validate`, `fmt --check`, `clippy -D warnings`, and **844 passed / 0 failed / 0 ignored** workspace tests. | [xtask-check.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/xtask-check.log) |
| 2 | `cargo test --locked -p mcbtodo-workflow --test v2_types_and_expr -- --nocapture` | `0` | 7/7 passed: v2 types, closed schema versions/fields/cycles, canonical codec, duplicate keys/UTF-8/overflow/bounds, restricted expressions & budgets, `work.query@1` descriptor. | [v2-types-expr.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/v2-types-expr.log) |
| 3 | `cargo test --locked -p mcbtodo-application --test workflow_v2_work_query -- --nocapture` | `0` | 3/3 passed: synthetic Vault `work.query@1` parity, UUID tie-break, partial/no-match, source revisions, capability/budget/32 KiB/group_by/timezone/SnapshotReplay gates, fixture cross-check & Vault byte preservation. | [v2-work-query.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/v2-work-query.log) |
| 4 | `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | `0` | `Vault is valid (Asia/Shanghai)`. | [example-validate.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/example-validate.log) |
| 5 | `cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker` | `0` | Built default binaries cleanly. | [build-bins.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/build-bins.log) |
| 6 | `cargo xtask smoke-workflow-history --bin-dir target/debug` | `0` | Historical revision `8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9` preserved run, trace, artifact, WorkUnit Evidence, completion, proposal, and backup/restore. | [smoke-workflow-history.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/smoke-workflow-history.log) |
| 7 | `cargo xtask smoke-action-registry --bin-dir target/debug` | `0` | Original revision `5d5dcde33fa5533350f38e66d84c8903bdaf91bd06f72cfc265ba7586af50ef7` & extension revision `88a816290a13381cada0292d6f3f25cdc4e4322a1f288fcb43df151ebe635953` passed including manifest tamper rejection and restart replay. | [smoke-action-registry.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/smoke-action-registry.log) |
| 8 | `cargo build --locked -p mcbtodo-daemon --features effect-crash-test` | `0` | Built crash-checkpoint debug Daemon. | [build-daemon-crash.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/build-daemon-crash.log) |
| 9 | `TMPDIR=/tmp cargo xtask smoke-effect-receipts --bin-dir target/debug` | `0` | All 6 crash windows (`before-intent` through `after-receipt`) and all 5 conflict cases (`edited-task`, `deleted-task`, `moved-task`, `edited-project`, `occupied-destination`) passed. (`TMPDIR=/tmp` kept Unix socket paths within Linux `SUN_LEN` inside nested sandbox temp dir.) | [smoke-effect-receipts.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/smoke-effect-receipts.log) |
| 10 | `cargo build --locked -p mcbtodo-daemon` | `0` | Restored default non-crash Daemon binary. | [rebuild-daemon-default.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/rebuild-daemon-default.log) |
| 11 | `git status --porcelain=v1 --ignored -- examples/vault tests/fixtures` | `0` | Empty output (zero writes to example Vault or repo fixtures). | [fixtures-clean.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-workflow-typed-query/fixtures-clean.log) |

## E. Scope & Follow-on Handoff

- **Verified**: Workflow v2 type system, closed schema registry, deterministic canonical codec, restricted expression compiler/evaluator, `work.query@1` descriptor/binding, executable read-only `work.query@1` Application adapter backed by Phase 2 `work_query`, and full preservation of v1 workflow/Action/approval/effect gates.
- **Deferred to `task_43ff5085a901` (v2 publication & execution)**: `mcbtodo.workflow/v2` YAML parser and IR compiler, `workflow-versioned.sqlite3` run/instance/wait/approval persistence, `ForEach`/`Join`/`Wait` scheduling, v2 `simulate`, and Daemon/CLI/IPC routing for v2 runs.
