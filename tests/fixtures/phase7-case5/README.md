# Phase 7 & §18 Case 5 Offline Synthetic Acceptance Fixture

Item `#62` starts at fixed commit `8518291289b79f4d3c6bf3c532b9f57cc331598a` and delivers a minimal, deterministic, offline synthetic fixture package for roadmap **§10**, **§11**, **Phase 7 (Context & Agent)**, and **§18 Case 5 (Code Project Management)**.

## What Is Included

- `vault/`: Two isolated Projects (`Atlas Cache` `70000000-...-0001` and `Boreal Ledger` `70000000-...-0002`) and 6 native `mcbtodo.work-item/v2` WorkItems (`A1` target, `A2` completed prerequisite, `A3` blocked dependent, `B1`/`B2` unrelated Project B items, `U1` standalone unassigned item). Both projects and the unassigned item share the keywords `retry-backoff` and `eviction-window`; Project B and `U1` carry distinct synthetic egress-detection canaries (`MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C` and `MCBTODO_SYNTHETIC_EGRESS_CANARY_UNASSIGNED_4D2E8B`).
- `git-sources/`: Small deterministic source trees materialized offline by `verify.mjs` into two genuine local Git repositories (`repos/atlas-cache` with 2 deterministic commits `8f5c0d15…` → `db50d2f6…`, and `repos/boreal-ledger` with 1 canary commit `dab30932…`).
- `providers/github/`: Offline synthetic GitHub Issue responses (`issue-142.json` for Project A, `issue-88-boreal.json` for Project B with canary, and `issue-404-missing.json` for partial-missing-input testing).
- `providers/mcp/`: Offline synthetic MCP ContextProvider responses (`resources-list.json`, `resource-atlas-spec.json`, `resource-boreal-canary.json`, and `resource-missing.json`).
- `agent/`: Bounded deterministic local `AgentJob` + `ContextSnapshot` (`agent-job.json`, 2,621 B ≤ 8,192 B `max_bytes`), bounded deterministic local Agent output & pending `ChangeSet` (`deterministic-plan-output.json`, 2,377 B ≤ 4,096 B `max_output_bytes`), and authorized offline `agents.toml` sample.
- `negative/`: Negative fixtures for unauthorized policy, wrong-project binding, partial missing input, budget exceeded (context & output), and stale revision.
- `manifest.json`: Frozen UUIDs, `EntityRef`s, deterministic Git commit/tree/blob SHAs, raw SHA-256 digests, query expectations, and forbidden egress substrings.
- `verify.mjs`: Deterministic materializer and offline verifier (Bun).
- `CASE5_PLAN.md`: Full step-by-step Case 5 real-test plan (Steps 1–6 product wiring & observable states, 7 negative/invariant assertions, baseline vs. Phase 7 product replay gate matrix).

## Offline Verification & Replay Commands

All commands run strictly offline against temporary directories, never touching `~/.mcbtodo`, real Git remotes, network services, or credentials.

1. **Offline fixture-only verification** (dual independent directory rebuild reproducibility, stable IDs, raw byte digests, Git SHAs, cross-reference & canary/budget detector checks):
   ```sh
   bun tests/fixtures/phase7-case5/verify.mjs verify
   ```

2. **Full baseline verification** (adds real baseline `mcbtodo` CLI `validate`, `vault list-work-items`, unscoped vs. Project-A-scoped `query`, read-only `mcp serve` zero-write invariance, stale-revision rejection, and approved completion unblocking `A3`):
   ```sh
   cargo build --locked -p mcbtodo
   bun tests/fixtures/phase7-case5/verify.mjs verify --bin-dir target/debug
   ```

3. **Materialize a fresh isolated copy for Phase 7 product-path replay** (for downstream `task_a2670d21ce63`, `task_33e775351ffa`, `task_757d0bd496aa` after the formal Phase 6 successor):
   ```sh
   replay_dir=$(mktemp -d /tmp/mcbtodo-p7c5.XXXXXX)
   bun tests/fixtures/phase7-case5/verify.mjs materialize "$replay_dir/sample"
   ```

## Acceptance Report & Raw Logs

See [evidence/phase7-case5-fixture/report.md](../../../evidence/phase7-case5-fixture/report.md) for the recorded verification results, exact exit codes, raw logs, and commit provenance.
