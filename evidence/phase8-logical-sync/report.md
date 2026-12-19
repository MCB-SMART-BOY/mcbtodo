# Phase 8 offline WorkItem exchange

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-logical-sync)。当前复测见[工程手册](../../docs/engineering.md)。

Acceptance date 2026-11-30. Base `a8b8daccddfd01dbecfb62b02d9cf7f45c6acd6f`.
The checks ran in the isolated worktree on Linux AArch64 with Rust 1.100.0
and temporary synthetic Vaults. Build jobs were limited to two. The logs
use `<worktree>` for the checkout path and omit trailing PTY padding.

## Reproduce

```sh
export CARGO_BUILD_JOBS=2
cargo test --locked -p mcbtodo --test logical_sync -- --nocapture
cargo test --locked -p mcbtodo-vault logical_sync -- --nocapture
cargo test --locked -p mcbtodo backup_omits_inactive_logical_sync
cargo xtask agent validate
cargo xtask check
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
cargo build --locked --workspace --bins
cargo xtask smoke --bin-dir target/debug --sandbox
```

The focused tests print the real CLI argv, exit status, stdout byte length
and SHA-256, and before/after file inventories. The failure checks invoke the
Vault implementation in a subprocess of the test executable and exit from
its publication checkpoints. [Focused acceptance log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-logical-sync/acceptance.log)

The workspace gate log contains the agent registry check, the workspace
format, lint and test checks, and example Vault validation.
[Workspace gate log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-logical-sync/workspace-check.log)

The workspace binary build and the sandbox smoke test both exited 0.
[Sandbox smoke log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-logical-sync/sandbox-smoke.log)

## Observed

- A → B created three WorkItems. A second CLI invocation loaded the hierarchy,
  inherited Project and cross-Project prerequisite. B → A updated a
  prerequisite using the shared base and retained its existing local filename.
  Two exports of the initial selection in different argument orders produced
  1,363 bytes with SHA-256 `bd8f34c122f8269e36a7891a5c1e7413406a3a862cef551fb0e7ae41f4ffbf8b`.
  After the return exchange both sides exported 1,382 bytes with SHA-256
  `d24212d156b8aa4f220b839ee60b70bdfac5f25f115b2a15dced734cc02d0831`.
- A valid preview and rejection of missing or incorrect confirmation preserved
  the recipient's full file inventory. Repeat apply reported three unchanged
  records. Legacy Task, local note and Project bytes remained identical.
  An index, a journal canary and a credential canary were absent from exports.
- Missing Projects, a missing bundled native reference, wrong Markdown digest,
  invalid JSON, unsupported version, path field and a self-dependency all
  failed with exit 1 and preserved recipient bytes. Explicit selection of a
  legacy Task failed with exit 1. Independent changes on both Vaults produced
  `stale_revision` at the receiving Vault. The confirmation from before the
  conflicting edit also failed with exit 1.
- A held writer lock blocked publication. A writer that ran between preflight
  and locking caused the locked recheck to reject the whole batch. A
  forced exit with code 97 after staging left both rows absent and retry
  published both. A forced exit with code 97 after exchange and before
  root-directory sync left both rows visible and retry reported zero writes.
  The bytes of an unrelated file survived both windows. Backup/restore
  retained the active WorkItem bytes and skipped the inactive staging
  directory.

## Final candidate follow-up (`task_d3216b17adf6`)

- Exercise native
  WorkItems and Project references alongside any newly admitted families.
  Project body updates, deletions/tombstones, legacy Task/WorkUnit, Inbox,
  calendar and reminders each need explicit identity, revision and reference
  rules before admission. Workflow Binding, Evidence, Workflow revisions and
  completion facts need a verified referenced-history contract. Keep local
  credentials, runtime databases and derived indexes outside the allowlist.
- Re-run with the actual final-candidate artifacts and the
  intended user-operated file transfer, including the reverse transfer.
  A connected transport needs separate review of sender authorization,
  integrity, replay and delivery acknowledgments before enabling it.
- Re-run the pre-exchange and post-exchange/pre-sync
  failures on candidate filesystems. Add post-sync/pre-response loss,
  actual disk-full or fsync failure, process kill during publish, and
  storage restart or power-loss recovery. Exercise first-directory creation
  and replacement of existing rows under each relevant fault. A Stage or
  Exchanged process-exit test verifies restart visibility on the live
  filesystem. Power-loss durability and cross-platform filesystem behavior
  remain unverified.
