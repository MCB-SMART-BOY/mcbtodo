# Native WorkItem cross-project dependency acceptance

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/native-workitem-dependencies)。当前复测见[工程手册](../../docs/engineering.md)。

Run on November 25, 2026, on Linux AArch64 with Rust 1.100.0, Bun 1.4.5
and tmux. The local candidate directly descends from preview commit
`4564b3fcce355eda628cc8157779ef7463ba498f`, whose parent is
`5bc5776067da9f038312dcb7fd4cdc19be03b620`. The candidate SHA and parent
chain are recorded in `candidate-identity.txt` in the local evidence directory.

## Routes and write policy

The shared Outline projection supplies each WorkItem's UUID, status, effective
Project and source-byte revision. The detailed CLI and MCP projections include
the dependency UUIDs and field capabilities. The legacy Graph is a separate
WorkUnit DAG with its own review, write and IPC routes.

Native add and remove accept a v2 target and a prerequisite UUID for any
existing v2 WorkItem, v1 Task or v1 WorkUnit. The prerequisite may belong
to another Project. The unified validator checks duplicate edges and cycles
without using containment edges. Vault checks the target's observed revision
under the canonical writer lock, then rechecks the target and the relevant
prerequisite closure before atomic replacement.

Repeated adds reject. Removing an existing prerequisite that is already absent
returns the current revision and preserves the bytes. Archived targets accept
only that no-op. Edits on completed targets must leave all remaining
prerequisites satisfied. Lifecycle, containment and completion history are
preserved. The native edit reads readiness from Markdown and leaves pending
legacy completion recovery to the existing journal entry points.

## Observations

| Check | Observed result |
| --- | --- |
| Explicit Vault and default Daemon | CLI created two Projects and the prerequisite. TUI created a native dependent in the second Project. Both routes supported cross-project add and remove, and Outline refreshed from blocked to ready while retaining selection. |
| Reopen and revision | A new TUI process found the same UUID in the same Project. CLI matched its revision to the persisted file SHA-256. Content-changing writes returned a new revision. Removing an already absent edge preserved the revision and inventory. |
| Rejections | CLI rejected stale revisions, reverse cycles, duplicates, self-dependencies, a Project UUID, a missing item, malformed UUID and missing prerequisite argument. Both TUI routes rejected reverse cycles and malformed or missing prerequisite UUIDs. For the connected TUI stale case, the verifier temporarily stopped its fixture Daemon, changed the selected target's estimate through an isolated second CLI, then submitted the old Outline revision. TUI displayed `Revision changed` and kept the dependency and updated estimate. The Vault file hashes, inodes and modification times matched across each rejection. |
| Mixed sources | Both CLI routes accepted v1 Task and v1 WorkUnit prerequisites, projected both as blockers and restored readiness after removal. The legacy Markdown inventories and completion exports matched. Vault tests also covered a containment child as a legal prerequisite, completion constraints, pending legacy journal bytes and quoted block-sequence `depends_on` with CRLF and YAML anchors. |
| Previous entry points | Workspace smoke covered recursive capture, lifecycle, planning, Evidence and isolated Daemon behavior. The fixed preview fixture preserved legacy CLI, MCP, Graph, workflow publication, run history, completion journal, trigger cursor and receipts across preview, backup/restore and Daemon reopen. The fixture comparison allowed the intended new native `depends_on` write capability. The wire regression verified the existing WorkUnit request shape and the typed native request. |

## Reproduction and retained evidence

The local evidence directory is `/var/tmp/mcbtodo-dependency-VowIRW`.
`pty-complete/` contains CLI arguments and exits, before/after inventory
digests, raw PTY bytes, decoded screen captures and the foreground Daemon
output. The final `gate.log` records 771 passing workspace tests.
`check-acceptance.log` records the passing focused checks. `examples-smoke.log`
and `legacy.log` record the passing example and compatibility runs. The isolated fixture
comparison uses archive commit `0d5c8abb7f799d020a4130c0a67f9cb470add1cc`
and binaries from the fixed preview branch. `legacy-verifier.patch` records
the single expected projection adjustment in that comparison.

```sh
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
bun evidence/native-workitem-dependencies/verify.mjs "$evidence/pty-complete"
cargo test --locked -p mcbtodo-vault native_dependency
cargo test --locked -p mcbtodo-vault completed_work_item_can
cargo test --locked -p mcbtodo-protocol --test wire
cargo xtask agent validate
cargo xtask check
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
cargo xtask smoke --bin-dir target/debug
git diff --check
```

## Phase 2 Application write path

Use `VaultCommands::edit_work_item_dependency` with `WorkItemDependencyEdit`,
the target UUID and the source revision originally shown to the caller.
Keep graph validation, canonical lock ownership, relevant source rechecks
and publication inside Vault. Preserve nonblocking outcomes for the
default Daemon and distinguish revision conflicts, rejected requests and
publication with directory sync uncertainty. After a successful write,
invalidate the WorkItem projections and refocus by UUID when the new rows
arrive. Preserve the additive native request and the existing WorkUnit
Graph and journal routes.
