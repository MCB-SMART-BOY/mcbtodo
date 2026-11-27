# Recoverable Task creation

The fixture opts into `task.create` with `action_version: 2`. It uses the
Rust OS project from the disposable test Vault. The first report provides
committed history before the Task effect. The final report checks that a
successful receipt lets the workflow continue.

The smoke uses Run UUID `40000000-0000-4000-8000-000000000038`. At step
index `1`, `create` derives EffectId and Task UUID
`95a5715e-51ee-5f81-a29d-38e7182e95da`. On a running disposable workspace,
`workflow artifact <run-id> 1` returns the JSON receipt. Its `observation`
records whether the attempt published or reconciled the Task. For an
uncertain run, `workflow inspect <run-id>` reports `outcome_unknown` with
the EffectId and reason.

## Process crash and restore smoke

Run from the repository root on Linux. Each case creates temporary
workspaces and uses the real CLI and Daemon. The debug build enables
the process abort checkpoints.

```bash
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker \
  --features mcbtodo-daemon/effect-crash-test
(ulimit -c 0; env -u DBUS_SESSION_BUS_ADDRESS -u MCBTODO_TEST_EFFECT_CRASH \
  cargo xtask smoke-effect-receipts --bin-dir target/debug)
```

| Daemon abort checkpoint | Vault witness at crash | Receipt after recovery |
| --- | --- | --- |
| Before intent commit | Neither stage nor Task | `published` |
| After intent commit | Neither stage nor Task | `published` |
| Before Task visibility | Durable stage | `published` |
| After Task visibility | Task | `reconciled` |
| Before receipt commit | Task | `reconciled` |
| After receipt commit | Task | Original `published` receipt |

For every window the smoke backs up the stopped workspace and restores it
into a fresh home before resuming. It checks one Task and one receipt in
each workspace, the Task bytes, the preceding and following steps, and
receipt stability on another restart. Conflict cases cover editing,
moving or deleting the published Task, editing the project before
publication, and copying the exact staged bytes to the destination while
the stage still exists. Each conflict preserves the manual change and
remains `outcome_unknown` after restart and restore.

The Action runs in the Daemon. The ordinary `smoke --sandbox` suite
exercises the packaged-process path with the real Worker, including
interrupted script behavior. The [historical v1 fixture](../workflow-history/README.md)
provides the compatibility comparison using `smoke-workflow-history
--baseline-bin-dir`.
