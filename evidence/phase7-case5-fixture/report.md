# #62 Acceptance Report: §18 Case 5 & Phase 7 Offline Synthetic Fixture

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture)。当前复测见[工程手册](../../docs/engineering.md)。

Verification date: **2026-11-29** (Linux AArch64, strictly offline, isolated temporary directories & temporary `HOME`, zero network calls, zero credentials, zero real Vault mutations, zero persistent services).

## 1. Fixed Commits & Scope

| Item | Value |
| --- | --- |
| Fixed baseline starting commit | `8518291289b79f4d3c6bf3c532b9f57cc331598a` |
| Fixture & verifier commit | `4d8ce90f47f7459b83dafa2c9e8d701c4adf873c` (`Add Phase 7 Case 5 offline synthetic acceptance fixture and verifier`) |
| Branch (local, unpushed) | `MCB-SMART-BOY/phase7-case5-fixture` |
| Toolchain | `bun 1.4.5`, `git 2.56.1`, `cargo 1.100.0`, `uv 0.13.10` |
| Scope | Strictly limited to test fixture (`tests/fixtures/phase7-case5/`), offline verifier (`verify.mjs`), Case 5 test plan (`CASE5_PLAN.md`), and acceptance evidence (`evidence/phase7-case5-fixture/`). No production Rust code modified; downstream `task_a2670d21ce63`, `task_33e775351ffa`, and `task_757d0bd496aa` integrate from the formal Phase 6 successor. |

## 2. Synthetic Fixture Inventory & Stable Identities

All fixture assets live under [`tests/fixtures/phase7-case5/`](../../tests/fixtures/phase7-case5/README.md) with frozen expectations in [`manifest.json`](../../tests/fixtures/phase7-case5/manifest.json) and the full 6-step wiring & assertion specification in [`CASE5_PLAN.md`](../../tests/fixtures/phase7-case5/CASE5_PLAN.md).

- **Two isolated Projects + 6 native v2 WorkItems (`vault/`)**:
  - Target Project A (`Atlas Cache`, `70000000-0000-4000-8000-000000000001`): `A1` target (`71000000-...-0001`, `todo`/`ready`, raw SHA-256 `4d809881a0e2d8cedb3fb0a435b61b9906b07f9ad745acb5533660345eba81ac`), `A2` completed prerequisite (`71000000-...-0002`, `completed`), `A3` blocked dependent (`71000000-...-0003`, `todo`/`blocked` on `A1`).
  - Isolated Project B (`Boreal Ledger`, `70000000-0000-4000-8000-000000000002`): `B1` (`72000000-...-0001`) and `B2` (`72000000-...-0002`).
  - Standalone Unassigned WorkItem `U1` (`73000000-...-0001`, `project_id: null`).
  - **Shared keyword collision**: `retry-backoff` (and `eviction-window`) appear across Project A, Project B, and `U1`.
  - **Synthetic egress canaries (non-secret test markers)**: `MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C` (embedded in Project B `project.md`, `B1`, `B2`, `repos/boreal-ledger`, `issue-88-boreal.json`, `resource-boreal-canary.json`) and `MCBTODO_SYNTHETIC_EGRESS_CANARY_UNASSIGNED_4D2E8B` (embedded in `U1`).
- **Deterministic real local Git repositories (`git-sources/` → materialized `repos/`)**:
  - `repos/atlas-cache`: base commit `8f5c0d1505c955287b51cbce72bac2bfb92825b1` → pinned target commit `db50d2f6960b7b49e347876e714a51da5d2aaae2` (tree `df1628b3373cd7b906e7a7ce247f93c85782b080`), containing `README.md`, `src/retry_backoff.rs` (`9374edbc…`), `tests/retry_backoff_test.rs` (`464390d5…`).
  - `repos/boreal-ledger`: commit `dab309321bb6a3f875a1dff3310193934ab68b6b` (tree `bf2d84097032f9cebdfd53fb1157dd6fbd91afcb`), carrying `retry-backoff` and the Boreal canary.
- **Offline provider responses (`providers/`)**:
  - GitHub: `issue-142.json` (Project A, raw SHA-256 `9b8a47f7…`, referencing `db50d2f6…`, `src/retry_backoff.rs`, and `A1`), `issue-88-boreal.json` (Project B canary), `issue-404-missing.json` (404 partial-missing stub).
  - MCP: `resources-list.json`, `resource-atlas-spec.json` (`mcp://atlas-context/docs/retry-backoff-spec.md`, raw SHA-256 `cbe6a0fc…`), `resource-boreal-canary.json` (Project B canary), `resource-missing.json` (JSON-RPC `-32002` missing stub).
- **Bounded deterministic local Agent & negative fixtures (`agent/`, `negative/`)**:
  - `agent/agent-job.json`: `ContextSnapshot` of 5 Project A items, compact size **2,621 B** (≤ `max_bytes` 8,192 B), **0** forbidden/canary hits.
  - `agent/deterministic-plan-output.json`: structured plan, Evidence (`run_id: 74000000-...-0001, step_index: 4`), and pending `ChangeSet` (`76000000-...-0001`) pinned to `A1` raw SHA-256 `4d809881…`, compact size **2,377 B** (≤ `max_output_bytes` 4,096 B), **0** forbidden/canary hits.
  - Negative fixtures covering all 7 assertions: `agents-policy-unauthorized.toml`, `wrong-project-request.json`, `partial-missing-input.json`, `over-budget-output.json` (4,508 B > 4,096 B; context request 12,288 B > 8,192 B), `stale-revision-changeset.json`, pre-approval zero-write invariant, and canary egress detector self-test.

## 3. Executed Replay Commands, Exit Codes & Raw Logs

All checks ran against fixture commit `4d8ce90f47f7459b83dafa2c9e8d701c4adf873c` on baseline `8518291289b79f4d3c6bf3c532b9f57cc331598a`. Exact exit codes are archived in [`exits.tsv`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture/exits.tsv) and SHA-256 checksums in [`logs.sha256`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture/logs.sha256).

| # | Replay Command | Exit | Key Verified Output | Raw Log |
| --- | --- | --- | --- | --- |
| 1 | `bun tests/fixtures/phase7-case5/verify.mjs verify` | `0` | Dual-directory rebuild equal (`c46b0c99…`, 28 files, vault `fc7cd3b2…`); all Git SHAs, raw SHA-256s, cross-references, budgets (`2,621 B` / `2,377 B` / `4,508 B`), missing Git commit (`exit 128`), and canary detector self-test (`caught_both_canaries`) passed. | [`01-verify-offline.log`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture/01-verify-offline.log) |
| 2 | `cargo build --locked -p mcbtodo && bun tests/fixtures/phase7-case5/verify.mjs verify --bin-dir target/debug --out evidence/phase7-case5-fixture/verify-summary.json` | `0` | All offline gates plus real baseline `mcbtodo` CLI & MCP checks: `validate` exit `0`; `list-work-items --all-schemas` exact 6 UUIDs & revisions; naive `--search retry-backoff` hit **5** items (A1, A2, B1, B2, U1) vs. Project-A-scoped query hit **2** items (A1, A2); read-only `mcp serve` preserved Vault tree SHA-256 `fc7cd3b2…` (zero writes); stale revision rejected (`exit 1`, `mcbtodo: stale revision for document 71000000-0000-4000-8000-000000000001`, zero writes); matching revision completed `A1` (`d12df449…`), flipped `A3` readiness `blocked -> ready`, and kept `B1`/`B2`/`U1` raw bytes untouched. | [`02-verify-baseline-cli-mcp.log`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture/02-verify-baseline-cli-mcp.log) · [`verify-summary.json`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture/verify-summary.json) |
| 3 | Independent two-directory rebuild (`mktemp -d` ×2 → `verify.mjs materialize` → `diff -u` on `materialized-inventory.json` and `verify.mjs tree --exclude-git`) | `0` | `dir1_inv_sha256 == dir2_inv_sha256 == 94436b288d1ce905c16c01dd252b6f8927d9e65ff12ba50101f89a54ba1ea3ae`; `atlas-cache HEAD == db50d2f6960b7b49e347876e714a51da5d2aaae2`; `boreal-ledger HEAD == dab309321bb6a3f875a1dff3310193934ab68b6b`; `DUAL_REBUILD_DIFF=EMPTY_EQUAL`. | [`03-dual-rebuild-diff.log`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture/03-dual-rebuild-diff.log) |
| 4 | `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | `0` | Repository example Vault validated cleanly and remained untouched. | [`04-example-validate.log`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture/04-example-validate.log) |
| 5 | `cargo xtask check` | `0` | `rustfmt`, `clippy --all-targets -D warnings`, agent registry check, and all **834** workspace tests passed with zero regressions. | [`05-xtask-check.log`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase7-case5-fixture/05-xtask-check.log) |

## 4. Gate Classification: Current Baseline Fixture Gates vs. Phase 7 Product-Path Replay

### A. Verified on Current Baseline `8518291` (Current Fixture Gates)

1. **Dual independent directory reproducibility**: Identical normalized materialized tree SHA-256 (`c46b0c99…`), Vault tree SHA-256 (`fc7cd3b2…`), inventory JSON SHA-256 (`94436b28…`), and Git commit/tree/blob SHAs across independent `/tmp` directories.
2. **Stable identities & raw byte digests**: All 28 materialized files, 2 Projects, 6 WorkItems, 2 Git repositories, GitHub/MCP responses, and Agent fixtures match frozen SHA-256 digests and canonical IDs in `manifest.json`.
3. **Reference consistency & detector self-checks**: Cross-entity references (`A1` ↔ `Issue #142` ↔ `db50d2f6…` ↔ `src/retry_backoff.rs` ↔ `mcp://atlas-context/docs/retry-backoff-spec.md`), budget bounds (`2,621 B ≤ 8,192 B`, `2,377 B ≤ 4,096 B`, negative `4,508 B > 4,096 B`), missing Git commit failure (`exit 128`), and positive canary detector self-test (`caught_both_canaries`).
4. **Live baseline CLI & MCP verification on temporary Vault**:
   - `validate` & `vault list-work-items --all-schemas` exact UUID/status/readiness/revision match.
   - Shared-keyword collision proof (`--search retry-backoff` returns 5 items across both projects + unassigned) vs. Project-A-scoped `query` (returns only `A1`, `A2`).
   - Read-only `mcp serve` (`list_projects`, `list_work_items`, `get_work_item`, `query_work_items`) with byte-identical pre/post Vault tree SHA-256 (zero writes).
   - Optimistic concurrency (`vault set-work-item-status`): stale revision rejected (`exit 1`, zero writes); valid revision completes `A1`, unblocks `A3` (`blocked -> ready`), and leaves Project B & `U1` raw bytes unchanged.

### B. Deferred to Phase 7 Product-Path Replay (Downstream from Formal Phase 6 Successor)

These gates MUST be replayed against the actual Phase 7 product implementation in `task_a2670d21ce63`, `task_33e775351ffa`, and `task_757d0bd496aa` using `verify.mjs materialize <tmp_dir>` (see [`CASE5_PLAN.md`](../../tests/fixtures/phase7-case5/CASE5_PLAN.md) §2–§4 for exact wiring and observable state assertions):

1. **Context Graph persistence & queries**: `EntityRef`, `Relation` (`Implements`, `References`, `Produces`, `Verifies`), `RelationProvenance`, and `ContextIndex`.
2. **ContextProvider adapters**: Offline-replayable `GitHubContextProvider`, `GitContextProvider`, and `McpContextProvider`, including fail-closed partial-missing-input handling (N3).
3. **Context Assembly & live egress isolation**: Enforcing `project_scope` (N2), `context_budget` (N4), and asserting zero canary / Project B / unassigned bytes in the live serialized payload captured at the local mock Agent boundary (N7).
4. **AgentJob execution & policy/budget enforcement**: Worker-side `agents.toml` authorization refusal on `negative/agents-policy-unauthorized.toml` (N1) and runtime `max_output_bytes` / call-count / wall-time enforcement on `negative/over-budget-output.json` (N4).
5. **Unified approval-gated `ChangeSet`**: Pre-approval zero-write invariant across Steps 1–4 (N6), stale-revision rejection at apply time (N5), and approved multi-op apply writing Context relations + WorkItem `evidence` (`vault work-item-evidence`) + `A1` status `completed` + `A3` `ready` transition while keeping Project B & `U1` untouched (Steps 5–6).
