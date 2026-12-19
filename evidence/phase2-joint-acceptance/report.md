# Phase 2 Joint Acceptance: WorkItem Query, Dependencies, Calendar & Todo Operations

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance)。当前复测见[工程手册](../../docs/engineering.md)。

Verification host date: **2026-11-28** (Linux AArch64, isolated temporary `HOME`, temporary Vault copies, and private runtime sockets).

## 1. Integrated Candidate & Fixed Commits

Branch `MCB-SMART-BOY/phase2-joint-acceptance` integrates the accepted Phase 2 successors (`#54` `3f0fd95`), all slices from product preflight `ca20ceb9d56d89efc03a5e9971f0a7576acd3f1a` (`#47` explicit migration apply, `#43` cross-project native WorkItem dependencies with `WorkspaceService` paths, `#25` large daemon calendar IPC streaming, and `#49` TUI calendar Esc-back navigation), the deterministic §18 10,244-WorkItem benchmark fixture (`#40` `ccb44fa`), and the Daemon query-snapshot cache optimization (`QueryCache`), while intentionally leaving `f04c9c5` (Application/Action Registry/Effect Receipts) to the subsequent Runtime convergence task:

| Layer / Candidate | Fixed Commit SHA | Notes |
| --- | --- | --- |
| Phase 1 joint recheck base | `00b980511a9ba963260c4a2f4f76318101e49f90` | Unified WorkItem read projection & migration preview |
| Phase 2 shared WorkItem query | `aec9d7c8e69e50e9b847274d851170ffbc2affbe` | Bounded V1 query AST across CLI, TUI, MCP |
| Phase 2 persistent Saved Views | `7eb4929` | Per-home `saved-views.toml` across CLI & TUI |
| Phase 2 direct editing & text search | `49437745fd59c3d5e91279e84f9830d839a7c038` | Shared `text` predicate & revision-checked `patch-work-item` |
| Phase 2 batch / move / recovery (`#54`) | `0ef25abb96bca92c709cfa27bc7a91f12e2c554d` + `3f0fd958fb080c8ab81c008903a7261ad7ec301d` | Cross-filter multi-select, hidden-mark guards, subtree moves, restore |
| Phase 1 explicit migration apply (`#47`) | `fef3d7e` | Applied from `workitem-migration-apply` (`candidate.patch` SHA-256 `0daffa4d45ef9f5e9a9ab6764873ba67c36dd22b6fe331e424468262d18cd3bc`) |
| §18 deterministic 10,244-WorkItem fixture (`#40`) | `7174e31` | Cherry-picked from `ccb44fa3ab67ebbc4c75e02a9a9054102f241eba` (`benchmarks/native-workitems/`) |
| §18 >50 ms P95 bottleneck fix & benchmark runner | `0fc22cada5a32c596178be348a04230eebd9da61` | Daemon `QueryCache` with immediate `inotify` invalidation (including `work-items/` & `.mcbtodo-work-item-migrations/`) + `bench_work_query_section18` + `section18_driver.mjs` |
| Large daemon calendar IPC streaming (`#25`) | `b529aff` | Integrated from `fddc284ca4bd27ed26ec2e7ce8503b59d70b64aa` using `WorkspaceService` paths |
| TUI calendar Esc-back navigation (`#49`) | `f20bdea` | Cherry-picked from `bfe3384f4d91db3f8a382d34e45b79062a51db78` |
| Cross-project native WorkItem dependencies (`#43`) | `bca1a78269afa16e85b1544672f002fd181ba61e` | Integrated from `39f42e7ca33e66f2bffaa978c2884312f3509168` + `0c67545`, preserving `vault_cli.rs` commands, `domain` public types, `document.rs` / `persistence.rs` migration-generation lock guards, and `QueryCache` write invalidation |
| QueryCache canonical Vault identity guard | `d502ba82d7310f8909178345b742820a38125055` | Validates resolved `(canonical_path, dev, ino)` on hot hits and before/after `Vault::load`, rebinding `VaultWatcher` on symlink swaps or directory replacements, failing closed on missing/broken targets, and removing spurious debounced invalidation in `WorkspaceService::tick` |
| QueryCache startup seed target binding (ABA fix) | `841f9da75fb767715e95348324c8c51cf17d9988` | Loads startup `PublishedSnapshot` directly from the watched canonical path via `PublishedSnapshot::load_at` and requires explicit `loaded_identity == watched_identity == current` in `QueryCache::open`, rejecting any A→B→A seed mismatch |
| QueryCache concurrent watcher-drain generation guard | `2f7863d45a85e0e0b7b44ad72b676e18a3eda4c8` | Advances `QueryCacheState::generation` on every watch event (`drain_immediate() == Ok(true)`), watcher error/re-creation, identity change, or target-resolution error so a concurrent cold loader can never republish a stale snapshot after a peer consumes the `inotify` event; verified deterministically across both finish orders (`A` before `B`, `A` after `B`) |

> **Baseline vs. Post-Fix Comparison**: Baseline §18 measurements (`bench-baseline/`) were collected on commit `7174e31` before the `QueryCache` fix; before-fix symlink-rebind failure evidence (`vault-rebind-before.log`, exit `1`) and Chief's `#25` historical-month replay (`/var/tmp/mcb25-review.u3FTpxrQ/`, archived in `calendar-25-historical-month/`) were executed on release commit `bca1a78269afa16e85b1544672f002fd181ba61e`; final post-fix §18 measurements (`bench-after/`), after-fix symlink-rebind verification (`vault-rebind-after.log`, exit `0`), and `xtask check` (820 tests) were executed on code commit `2f7863d45a85e0e0b7b44ad72b676e18a3eda4c8`.

## 2. Re-Executed Regression, Slice & Migration Verification (Commits `bca1a78` / `d502ba8` / `841f9da` / `2f7863d`)

All 17 isolated checks exited `0` (plus the preserved before-fix repro failure `vault-rebind-before.log` on `bca1a78`) using temporary `HOME`, temporary Vault copies, and private Unix sockets (`examples/vault` and `tests/fixtures` remained byte-untouched; `git status --porcelain=v1 --ignored -- examples/vault tests/fixtures` was empty):

| # | Check Command | Exit | Result Summary | Log |
| --- | --- | --- | --- | --- |
| 1 | `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` (`2f7863d`) | 0 | `rustfmt`, `clippy --all-targets -D warnings`, agent registry, and **820 unit/integration tests** passed (covering `#54`, `#47`, `#43`, `#25`, `#49`, legacy WorkUnit Graph, `query_work_items_reuses_cached_snapshot_and_observes_immediate_writes_and_errors`, `query_work_items_detects_vault_symlink_rebind_directory_replacement_and_invalid_targets`, `query_cache_open_rejects_aba_seed_from_different_target_and_binds_startup_seed`, and `concurrent_cold_load_cannot_republish_stale_snapshot_after_peer_drains_watcher`). | [xtask-check.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/xtask-check.log) |
| 2 | `cargo xtask agent validate` | 0 | Agent harness registry and workflow links validated. | [agent-validate.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/agent-validate.log) |
| 3 | `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | 0 | Example Vault validated cleanly. | [example-validate.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/example-validate.log) |
| 4 | `env TMPDIR=/tmp setsid -w cargo xtask smoke --bin-dir target/debug --sandbox` | 0 | Full Rust OS sandbox smoke passed (Bubblewrap + Nushell, worker crash/cancellation, stdio plugin probe, TUI proposal/workflow/watch/WorkItem PTYs). Note: `TMPDIR=/tmp` avoids Linux `SUN_LEN` (108-byte) overflow when the harness injects a long `TMPDIR`. | [smoke-sandbox.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/smoke-sandbox.log) |
| 5 | `cargo xtask smoke-workflow-history --bin-dir target/debug` | 0 | Historical workflow `8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9` preserved its run, WorkUnit Evidence, completion, and pending proposal. | [smoke-workflow-history.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/smoke-workflow-history.log) |
| 6 | `env TMPDIR=/tmp setsid -w cargo xtask smoke-vault-journey --bin-dir target/debug` | 0 | Inbox `60000000-0000-4000-8000-000000000021`, derived Task `066286fa-8aac-5a97-8d11-9567a6c2fb99`, proposals, and backup/restore verified across CLI, MCP, and TUI. | [smoke-vault-journey.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/smoke-vault-journey.log) |
| 7 | `env TMPDIR=/tmp setsid -w cargo xtask smoke-work-query --bin-dir target/debug` | 0 | All 10 frozen query cases across local CLI, Daemon CLI, MCP, and 20 real PTYs, 28×6 monochrome compact layouts, 32 KiB page budget pass & `result_too_large` rejection, Saved Views, direct editing/search, and `#54` dual-route cross-filter batch/move/restore (A/B UUIDs & original observed revisions, `N marked (M hidden)` & `c clear`, external edit to hidden item -> zero writes, refresh & re-mark -> both published). | [smoke-work-query.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/smoke-work-query.log) |
| 8 | `env TMPDIR=/tmp bun evidence/native-workitem-dependencies/verify.mjs <scratch>/dep-pty target/debug` | 0 | `#43` original Bun/tmux verifier passed on both `explicit-vault` and `default-daemon`: cross-project native dependency add/remove, readiness refresh, under-lock stale/cycle/duplicate/self/invalid rejections with untouched Vault hashes/inodes/mtimes, mixed v1 Task & WorkUnit prerequisites, and legacy completion preservation. | [dep-43-verify.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/dep-43-verify.log) |
| 9 | `env TMPDIR=/tmp bun evidence/workitem-migration-apply/verify.mjs tests/fixtures/workitem-phase1 target/debug target/debug` | 0 | `#47` reviewed batch migration apply, UUID/graph/metadata/Evidence/proposal/completion-rule preservation, replay, rollback, and backup/restore verified. (Comparing against the pre-`#43` baseline `00b9805` differs solely on the intended `#43` `depends_on.native_command_write: unsupported -> supported` capability upgrade on native rows.) | [migration-apply-verify.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/migration-apply-verify.log) |
| 10 | `env TMPDIR=/tmp bun evidence/workitem-migration-preview/verify.mjs tests/fixtures/workitem-phase1 target/debug target/debug` | 0 | Byte-identical read-only migration preview regression passed. | [migration-preview-verify.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/migration-preview-verify.log) |
| 11 | `cargo test --locked -p mcbtodo-vault migration::tests -- --nocapture` | 0 | All 3 migration fault-injection tests passed: cross-process exit (`73`) at durable boundary, conflict detection on recovery, and injected apply/rollback I/O failure recovery. | [migration-fault-tests.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/migration-fault-tests.log) |
| 12 | `bash /var/tmp/mcbtodo-phase2-joint-prep.kPzsb2ip/native-migration-replay.sh target/release/mcbtodo <sha256> <ccb44fa-checkout>` | 0 | 10,244-WorkItem native-scale migration replay passed (`PASS 2013e6fe-fa34-4949-89ee-4c4a14d5b775`): zero-estimate unit rejected with exit 1 & unchanged inventory; 2 v1 records migrated (`10242` native, `10244` total); rolled back with byte-identical Vault SHA-256 inventory and query output. | [native-migration-replay.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/native-migration-replay.log) |
| 13 | `setsid -w uv run --no-project /var/tmp/mcbtodo-phase2-joint-prep.kPzsb2ip/calendar_pty.py <standalone-spec>` | 0 | `#49`/`#25` standalone release TUI PTY on 10,244-WorkItem Vault (`NO_COLOR=1`): `2027-01-31` → `l` → `Month 2027-02-01` → `Enter` → `Agenda 2027-02-01` (`Esc Month`, `Fixture Focus Anchor`) → resize `28×6` → `Esc` → `Month 2027-02-01` → resize `110×52` → `Enter` reopen → `q` (exit 0); Vault SHA-256 identical before/after. | [calendar-standalone.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/calendar-standalone.log) · [calendar-standalone-pty.txt](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/calendar-standalone-pty.txt) |
| 14 | `setsid -w uv run --no-project /var/tmp/mcbtodo-phase2-joint-prep.kPzsb2ip/calendar_pty.py <daemon-spec>` | 0 | `#49`/`#25` Daemon-connected release TUI PTY on 10,244-WorkItem default Vault (exercising `#25` streamed Daemon calendar IPC + `#49` cross-month Esc-back & `28×6` resize): all steps passed (exit 0); Vault SHA-256 identical before/after. | [calendar-daemon-run.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/calendar-daemon-run.log) · [calendar-daemon-pty.txt](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/calendar-daemon-pty.txt) · [calendar-daemon.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/calendar-daemon.log) |
| 15 | `bun evidence/phase2-joint-acceptance/verify_mixed_and_personal_todo.mjs target/debug tests/fixtures/workitem-query evidence/phase2-joint-acceptance/mixed-and-personal-todo.json` | 0 | **16** mixed v1/v2 fixture & Saved Views checks + **17-action** personal todo end-to-end path passed. | [mixed-and-personal-todo.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/mixed-and-personal-todo.log) · [mixed-and-personal-todo.json](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/mixed-and-personal-todo.json) |
| 16 | `bash /var/tmp/mcbtodo-query-vault-link.nWcFq8ze/repro.sh target/release` (before on `bca1a78` vs. after on `2f7863d`) | **1 → 0** | **Before fix (`bca1a78`, exit 1)**: after atomic symlink swap `vault-a → vault-b`, `retarget-daemon` still returned stale `Past date` while `retarget-local` returned `Alternate vault title`. **After fix (`2f7863d`, exit 0)**: `retarget-daemon == retarget-local == Alternate vault title`, and subsequent edit inside `vault-b` returned `after-edit-daemon == after-edit-local == Edited alternate title`. Unit tests additionally verified real-directory-to-symlink swap, broken Markdown, dangling symlink, cache recovery, startup A→B→A seed rejection, and concurrent cold-load stale-publish prevention. | [vault-rebind-before.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/vault-rebind-before.log) · [vault-rebind-after.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/vault-rebind-after.log) |
| 17 | `#25` original acceptance script (`benchmarks/calendar-month/accept.py`, Chief replay on release SHA `bca1a78269afa16e85b1544672f002fd181ba61e`, `/var/tmp/mcb25-review.u3FTpxrQ/`) | 0 | Item 15 fixture (`7321577d…`, 32,500 WorkItems + 840 calendar events): `2022-06-01..2022-06-30` streamed in 2 frames (`[65347, 34486]` B, counts `[346, 162]`, **508 rows**, `ordered_sha256 = 60d72ae7…`); `2020-01-01..2020-01-31` streamed in 2 frames (`[65454, 894]` B, counts `[332, 4]`, **336 rows**, `ordered_sha256 = a12a1088…`); real Month/Day/Week PTYs, legacy Day/Week clients (`112`/`190` & `38`/`101` rows), mixed baseline/candidate compatibility, and before/after Vault file digests all verified (`build=0`, `build-projection=0`, `actual-daemon-and-pty=0`). | [source-identity.txt](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/calendar-25-historical-month/source-identity.txt) · [exits.tsv](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/calendar-25-historical-month/exits.tsv) · [live.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/calendar-25-historical-month/live.log) |

## 3. Mixed v1/v2 Fixture & Concurrency / Failure Consistency

Re-executed on `tests/fixtures/workitem-query/vault` across local CLI, Daemon CLI, MCP (`query_work_items`), and real local + Daemon PTYs (`smoke-work-query.log` + `mixed-and-personal-todo.json`):

- **All 5 built-in views + custom grouped query**: `today`, `overdue`, `next`, `waiting`, `completed`, and `grouped` matched `tests/fixtures/workitem-query/cases.json` at full JSON equality across local CLI, Daemon CLI, and MCP, and exact ordered UUIDs + group headers in 20 PTYs.
- **Ordered UUIDs & date/timezone**: Verified tie-breaking (`0001` before `0009`), `Asia/Shanghai` vs. `UTC` midnight crossing (`15:30:00Z` vs. `16:00:00Z`), strict overdue boundary (`15:30:01Z`), exact scheduled start (`15:45:00Z`), and America/New_York DST fold (`crates/application/tests/work_query.rs`).
- **Nulls, grouping & pagination**: Verified `estimated_minutes: null`, `planned_start: null` with `planned_end` omitted, `estimate_unset`, `not(due(on(today)))`, `group_by` (`project` with Unassigned last, `status`, `priority`, flat `key: null`, empty `groups: []`), `limit` truncation with `has_more: true/false`, near-limit 32 KiB page pass, and over-limit atomic `result_too_large` error.
- **Saved Views persistence & fault tolerance**: Verified `create`/`list`/`open`/`update`/`remove`, persistence across Daemon stop/restart, stale Project UUID returning `groups: []`, and corrupted `saved-views.toml` keeping built-in views working while failing custom views cleanly.
- **CLI/TUI concurrency & failure consistency**: Verified stale-revision conflict rejection (single edit, cross-filter batch edit on both visible and hidden marked targets, `#43` dependency edit, and Saved View concurrent rename) leaving disk bytes untouched and permitting fresh retry; verified explicit failure without silent fallback when the Daemon is disconnected; verified invalid query AST, parent/dependency cycles, wrong Project, and archived-item mutation rejections with zero writes.

## 4. Personal Todo Path (Available Phase 2 Portion — 17 Recorded Actions)

Executed in an isolated temporary `HOME` and running Daemon by [verify_mixed_and_personal_todo.mjs](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/verify_mixed_and_personal_todo.mjs) (exact machine record in [mixed-and-personal-todo.json](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/mixed-and-personal-todo.json)):

| Action # | Stage | Surface | Verified Outcome |
| --- | --- | --- | --- |
| 1 | Project creation | CLI | Created Project `55000000-0000-4000-8000-000000000001` (`个人 Q4 计划`). |
| 2 | Inbox capture | CLI | Captured Inbox `55000000-0000-4000-8000-000000000002` (`整理报销单据`). |
| 3 | Inbox triage | CLI | Triaged Inbox into Project, creating derived v1 Task (`16684f6b-e609-5f04-8535-069332b04854`). |
| 4 | Native WorkItem create | CLI | Created native v2 WorkItem `55000000-...-0010` under Project. |
| 5 | Child WorkItem create | CLI | Created child v2 WorkItem `55000000-...-0011` inheriting Project. |
| 6 | Built-in view query (`next`) | CLI + Daemon + MCP | Returned all 3 mixed v1/v2 items; Daemon CLI == MCP byte-identical JSON. |
| 7 | Saved View create | CLI | Created custom view `my-q4` (open items in Project, grouped by priority). |
| 8 | Saved View open | CLI + Daemon | Opened `my-q4` over Daemon IPC; returned 3 items across priority groups. |
| 9 | Text search | CLI + Daemon | Searched `季度评审`; matched parent WorkItem with observed revision. |
| 10 | Direct property edit | CLI | Patched priority, 60m estimate, today deadline, and timed plan; confirmed item appeared in `today` built-in view. |
| 11 | Batch preview (mixed v1/v2) | CLI + Daemon | Previewed `priority: high` across triaged v1 Task + child v2 WorkItem from saved query page. |
| 12 | Batch confirm | CLI + Daemon | Published both mixed v1/v2 updates (`result: "finished"`). |
| 13 | Structural subtree move | CLI + Daemon | Moved parent WorkItem to `independent` and back to Project; verified child file bytes remained untouched while inherited Project updated. |
| 14 | Complete WorkItem | CLI + Daemon | Transitioned child WorkItem to `completed`; verified in `completed` built-in view. |
| 15 | Restore WorkItem | CLI + Daemon | Restored child WorkItem (`completed -> todo`); verified back in `next` view. |
| 16 | Explicit v1 → v2 migration | CLI | Confirmed `inbox_capture` migration guard refused the inbox-linked triaged Task (`legacy_reference_requires_review`), then migrated a plain captured v1 Task (`55000000-...-0020`) via `migration-preview` + `migration-apply` (`state: "committed"`), confirming it surfaced as `source: "native"` in Saved View `my-q4`. |
| 17 | Backup & restore continuity | CLI | Backed up and restored into a fresh temporary `HOME`; verified restored Vault query output matched identically and confirmed the documented boundary that `saved-views.toml` is per-home client config outside backup inventory (`docs/storage-and-sync.md`). |

## 5. §18 Performance Verification (10,244 WorkItems, 50 ms P95 Gate)

### Hardware, Toolchain & Replayable Dataset

- **Host**: Linux `7.3.6-10-omarchy` AArch64, 20 logical CPUs (10× ARM Cortex-X925 + 10× ARM Cortex-A725, max 4.0 GHz), 120 GiB RAM, isolated Vault in `/tmp` (tmpfs).
- **Toolchain**: `rustc 1.100.0` (`--release`), `cargo 1.100.0`, `bun 1.4.5`, `uv 0.13.10`.
- **Dataset**: Generated deterministically by `uv run --no-project benchmarks/native-workitems/generate.py` (`seed = mcbtodo-section18-native-workitems-v1`, generator `ccb44fa3ab67ebbc4c75e02a9a9054102f241eba`): **10,244 WorkItems** (10,240 native v2 + 2 legacy Task + 2 legacy WorkUnit) + 5 Projects = 10,249 Markdown files.
  - Normalized tree SHA-256: `8e7d8daa9e7fc7a8c9518815ffa25e7cbcf94472e5475275e75c22e63105046d` (exact match to `benchmarks/native-workitems/manifest.json`)
  - WorkItems UUID set SHA-256: `ff9003731be3bb613b558aa37b329b17aca56bedd989e9bdb7aa5b7a326b687f`
  - Text search (`nwb-needle-07`, 40 matches) UUID set SHA-256: `7936c2940c2a397358beb578bee724e377bee92f3d6fa65430161184710954a4` (exact match to manifest)
- **Frozen Query Clock**: `timezone = Asia/Shanghai`, `as_of = 2027-02-05T02:00:00Z`.
- **Replay Command**:
  ```sh
  cargo build --locked --release -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
  cargo build --locked --release -p mcbtodo-client --example bench_work_query_section18
  scratch=$(mktemp -d)
  uv run --no-project benchmarks/native-workitems/generate.py "$scratch/data"
  bun benchmarks/workitem-query/section18_driver.mjs \
    target/release target/release/examples/bench_work_query_section18 \
    "$scratch/data" "$scratch/out" Asia/Shanghai 2027-02-05T02:00:00Z 20 100 50 20
  ```

### Boundary 1: Index / Snapshot Build Cost (`Vault::load`, 20 samples after 3 warmups)

| Run | Commit | Samples | Min (ms) | P50 (ms) | P95 (ms) | Max (ms) |
| --- | --- | --- | --- | --- | --- | --- |
| Baseline (pre-fix) | `7174e31` | 20 | 145.459 | 146.282 | 149.352 | 149.628 |
| Final integrated (post-fix) | `2f7863d` | 20 | 146.382 | 150.527 | 152.736 | 155.147 |

### Boundaries 2 & 3: Warm Snapshot Query vs. User-Facing Daemon IPC & CLI `--daemon` (Before vs. After Fix)

**Root Cause Diagnosed on Baseline (`7174e31`)**:
All 8 hot queries were **1.5–3.5 ms P95** on an already-built `Vault` snapshot, but **157.9–178.7 ms P95** over Daemon IPC (`daemon_client::query_work_items`) and **183.3–188.3 ms P95** via `mcbtodo query --daemon` — exceeding the **50 ms P95** target by >3×. Profiling the execution path showed `apps/mcbtodo-daemon/src/server/connection.rs` → `server::query_work_items` invoked `VaultQueries::new(...).query_work_items(...)`, executing a full disk `Vault::load` (~146–149 ms across 10,249 files) on every single IPC query. In addition, `crates/vault/src/watch.rs::VaultWatcher` did not watch `work-items/` or `.mcbtodo-work-item-migrations/`.

**Fix Applied (`0fc22ca` + `d502ba8` + `841f9da` + `2f7863d`)**:
1. Extended `VaultWatcher` to watch `work-items/` and `.mcbtodo-work-item-migrations/` (with `MODIFY` in addition to `CLOSE_WRITE`/`CREATE`/`DELETE`/`MOVED_*`) and added non-debounced `drain_immediate()`.
2. Added `QueryCache` owned by `WorkspaceService` and shared with the Daemon connection lane (`Arc<QueryCache>`), seeded directly from the watched canonical target via `PublishedSnapshot::load_at` (requiring explicit `loaded_identity == watched_identity == current` to rule out A→B→A startup races), checking resolved `(canonical_path, dev, ino)` identity before every hit and after every load so symlink rebinds or directory replacements immediately rebind `VaultWatcher` and reload, advancing `generation` monotonically on every write invalidation, `drain_immediate()` change, watcher error/re-creation, or identity change so a concurrent cold loader can never republish a stale snapshot after a peer drains the watcher, invalidated synchronously on every Daemon Vault write (including `#43` `EditWorkItemDependency` and `#54` `CommitWorkItemBatch`), and cleared whenever the target is missing or external Markdown fails validation.
3. Preserved 100% of query semantics: every single post-fix query on `2f7863d` produced the exact same `page_sha256`, row count, and `has_more` flag as baseline `7174e31`.

| Hot Query | Rows / `has_more` / Bytes | Verified `page_sha256` (Prefix, Baseline == Post-Fix) | Warm Snapshot P50 / P95 (`2f7863d`, ms, n=100) | Daemon IPC P50 / **P95** BEFORE (`7174e31`, ms, n=30) | Daemon IPC P50 / **P95** AFTER (`2f7863d`, ms, n=50) | CLI `--daemon` P50 / **P95** BEFORE (`7174e31`, ms, n=20) | CLI `--daemon` P50 / **P95** AFTER (`2f7863d`, ms, n=20) |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `preset_today` | 10 / `false` / 5,365 B | `189155fda5a4…` | 1.535 / 1.570 | 156.432 / **157.927** | 5.256 / **10.149** | 168.164 / **183.302** | 9.520 / **15.313** |
| `preset_overdue` | 7 / `false` / 3,514 B | `21b0c3189b48…` | 1.509 / 1.529 | 156.973 / **173.295** | 5.458 / **10.815** | 170.013 / **186.004** | 12.920 / **17.934** |
| `preset_next` | 50 / `true` / 20,090 B | `a7e7a290475a…` | 1.590 / 3.013 | 161.763 / **177.437** | 5.587 / **8.787** | 172.988 / **185.961** | 10.741 / **13.355** |
| `preset_waiting` | 50 / `true` / 25,016 B | `497500f332f6…` | 1.718 / 2.388 | 162.327 / **177.422** | 5.918 / **9.058** | 169.374 / **184.576** | 10.738 / **16.259** |
| `preset_completed` | 50 / `true` / 22,357 B | `b3908211c038…` | 1.615 / 1.668 | 157.996 / **174.860** | 5.610 / **9.172** | 169.637 / **185.938** | 12.678 / **16.976** |
| `project_harbor_open` | 50 / `true` / 25,138 B | `e59681a39355…` | 1.664 / 1.695 | 161.653 / **176.256** | 4.925 / **10.019** | 169.137 / **184.431** | 11.096 / **16.525** |
| `text_search_needle` | 40 / `false` / 16,814 B | `ea97bc08e931…` | 3.432 / 3.464 | 160.711 / **178.694** | 6.581 / **12.293** | 181.978 / **188.312** | 16.102 / **20.474** |
| `grouped_open_hot` | 50 / `true` / 24,605 B | `60e052de0cfb…` | 1.692 / 1.772 | 159.968 / **175.247** | 6.844 / **10.873** | 169.063 / **187.409** | 10.921 / **13.145** |

**Raw samples preserved**:
- Baseline (`7174e31`): [bench-baseline/summary.json](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/bench-baseline/summary.json), [bench-baseline/raw-rust-samples.jsonl](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/bench-baseline/raw-rust-samples.jsonl), [bench-baseline/raw-cli-daemon-samples.jsonl](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/bench-baseline/raw-cli-daemon-samples.jsonl)
- Post-fix (`2f7863d`): [bench-after/summary.json](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/bench-after/summary.json), [bench-after/raw-rust-samples.jsonl](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/bench-after/raw-rust-samples.jsonl), [bench-after/raw-cli-daemon-samples.jsonl](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/bench-after/raw-cli-daemon-samples.jsonl)
- Checksums: [logs.sha256](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase2-joint-acceptance/logs.sha256)

## 6. Deferred Scenarios for Phase 3 / Phase 4 & Runtime Convergence

- **Runtime Convergence (`f04c9c5`, next task)**: Application services, Action Registry, and Workflow Effect Receipts remain intentionally excluded from this Phase 2 data-plane SHA and will be merged in the dedicated Runtime convergence task.
- **Phase 3 (Interaction, Action Registry & Search/Lifecycle Extensions)**:
  - Unified Helix Space-Mode / Command Palette action registry across all views (beyond query workspace shortcuts and `:work-*` / `:saved-view` commands).
  - Full-text Markdown body search, SQLite FTS5 indexing, and relevance ranking (`workitem-query.md` §后续分期: current `text` search is bounded literal substring matching on titles and individual tags).
  - Soft-delete tombstones / archive unsealing (`archived` WorkItems remain read-only).
  - Cross-view multi-select outside the query workspace, and optional backup inclusion for `saved-views.toml` if promoted from per-home client config.
  - Explicit migration for inbox-linked v1 Tasks (`inbox_capture` back-references currently require manual review and are fail-closed).
- **Phase 4 (Time Management, Calendar & Native Workflow Convergence)**:
  - Full native WorkItem calendar time-management UX (interactive time-blocking, recurring WorkItem v2 rules, Month/Week/Day/Agenda/Timeline cross-view matrix on large Vaults).
  - Native WorkItem focus timer association & focus report attribution (focus timer and workflow binding/completion triggers currently bind to legacy v1 WorkUnits).
  - Caching for non-`QueryWorkItems` Daemon IPC projections (`Outline`, `Calendar`, `WorkUnitGraph`, `Inbox`) and incremental/partial index updates on single-file edits (currently a single write triggers one ~151 ms `Vault::load` reload on 10,244 items before subsequent queries hit the cache again).
  - Non-Linux (`macOS`/`Windows`) runtime daemon parity and cross-device sync conflict resolution.
