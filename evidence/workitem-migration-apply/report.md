# WorkItem v1 → v2 explicit migration acceptance

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-migration-apply)。当前复测见[工程手册](../../docs/engineering.md)。

Verified on November 27, 2026 using Linux AArch64, Rust 1.100.0 and Bun
1.4.5. All migration, fault injection and restore writes used synthetic
Vaults and temporary homes with private runtime sockets.

## Fixed inputs and candidate

| Input | Identity |
| --- | --- |
| Phase 1 joint acceptance base | `00b980511a9ba963260c4a2f4f76318101e49f90` |
| Mixed Vault fixture | `tests/fixtures/workitem-phase1` from the base tree |
| Fixture source provenance | `733570aa4d7c7e2087481aa4b65113b5e5aa36a0` |
| Historical workflow revision exercised | `8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9` |

The baseline binaries came from the Phase 1 joint acceptance checkout at
its fixed commit. The local `local/candidate-identity.txt` records the
candidate Git tree SHA, the SHA-256 of its complete patch from the base and
binary checksums. `local/candidate.patch` includes the worktree changes and
new source files. The worktree index and branch tip retain their original
state.

## Results

| Check | Result |
| --- | --- |
| Preview and initial unified read | The unchanged Phase 1 runner prepared the mixed Markdown, workflow history, completion and pending proposal. Baseline and candidate CLI/MCP rows matched. Candidate previews repeated deterministically with identical directory, content and symlink inventories across the whole temporary home. The original preview acceptance verifier also passed. |
| Reviewed batch and source revision | Apply and rollback used the original timezone. Omitting a v1 child, using another timezone, modifying a reviewed JSON field, or editing a selected source after preview returned an explicit error. Tests checked byte and tree equality on refusal. The Rust fault test confirmed that the Vault writer lock was held during revalidation. |
| Target and conversion conflicts | A pre-existing destination and a destination inserted after preview both blocked apply. Unknown YAML, recurrence and a broken prerequisite were rejected. The fixture also verified a pending completion intent, inconsistent completion event metadata and a corrupt Evidence artifact. Diagnostics were written to stderr with no success JSON. |
| UUID, graph and metadata | Migrated the v1 planning Task and its child together, a v1 dependent of the historical WorkUnit in its own batch, then the completed WorkUnit. Each UUID loaded once, its original path no longer loaded, and the archived source matched byte for byte. Prepared v2 bytes matched the published document. The parsed fields and Markdown body matched the reviewed mapping. Unselected documents kept their hashes. Unified CLI/MCP reads preserved Project, hierarchy, prerequisites, readiness and WorkItem fields apart from the expected schema, permission and revision changes. |
| Proposals and workflow history | A UTC pending proposal stopped the selected WorkUnit from migrating under Asia/Shanghai. Unrelated batches left the pending proposal bytes intact. Explicitly rejecting the synthetic proposal allowed the bound item to migrate and kept the rejected record and original expected revision. The same published revision, completed run, six ordered traversal steps, Evidence at step 5 and artifact remained readable. The original completion journal bytes, event and device IDs, Project and parent UUIDs were preserved. |
| Completion delivery and concurrent Daemon | A running fixture Daemon held the state lock and blocked apply. Once stopped, an enabled rule for the incomplete selected item still blocked it. Completing the item delivered one trigger with cursor `2` and one event/run receipt. Migration, backup/restore and Daemon reopen preserved the rule, progress and run identity. |
| Replay and rollback | Reapplying the same plan and UUID set in reverse order returned the original transaction. The Rust test also verified receipt replay after a subsequent native edit and refused rollback over that edit. CLI rollback in a restored workspace recovered the exact v1 bytes and unified WorkItem semantics. A repeat recovery returned the settled receipt. |
| Process interruption and I/O faults | A fixture subprocess exited with code `73` after publishing the first v2 file and removing the next v1 source. Ordinary loads refused the unsettled receipt. Recovery refused a conflicting target and succeeded after its removal. Independent I/O failures after removal in both apply and rollback reported the transaction UUID. Snapshot validation and locked completion access refused the unsettled batch. Recovery resumed the recorded rollback and the original bytes and active paths were restored. |
| Backup and restore | Executed the actual CLI commands against migrated homes. The restored Vault matched the source inventory apart from the live writer lock. Archive bytes, projections, history and proposal hashes survived reopen. An altered archive blocked recovery and prevented a backup from being published. |

For preflight failures, the verifier hashes every directory entry and regular
file, and includes symlink targets. The first failed write attempt on some
external fixtures may create the empty Vault lock file, which is excluded
in those specific comparisons. For interruption after publication begins,
the durable receipt identifies the partial batch and prevents an ordinary
reload until recovery settles it.

## Reproduction and logs

From a candidate checkout, set `baseline_bin` to a binary directory built
from the fixed base with the first command. The local run used
`../phase1-workitem-joint-recheck/target/debug`.

```sh
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
bun evidence/workitem-migration-apply/verify.mjs tests/fixtures/workitem-phase1 "$baseline_bin" target/debug
bun evidence/workitem-migration-preview/verify.mjs tests/fixtures/workitem-phase1 "$baseline_bin" target/debug
cargo test --locked -p mcbtodo-vault migration::tests -- --nocapture
cargo xtask smoke-workflow-history --bin-dir target/debug
cargo xtask smoke --bin-dir target/debug --sandbox
cargo xtask check
cargo xtask agent validate
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
cargo fmt --all -- --check
git diff --check
```

Raw build and test output is retained locally under
`evidence/workitem-migration-apply/local/`. `verify.log` captures the CLI
invocations, migration diagnostics, tree digests, Workflow history and
completion receipt comparison. `fault-injection.log` captures the subprocess
exit and injected failure diagnostics. The remaining logs capture the
preview regression, workflow-history smoke, sandbox smoke, workspace check
and quality checks with their exit codes. `logs.sha256` lists log checksums.

## Data and compatibility boundaries

Migration resolves declared references in the unified snapshot. It refuses
legacy recurrence and occurrences, unsupported metadata, unresolved v1
relationships, legacy focus references, conflicting pending/applying
proposals and Workflow state that it cannot verify. AI or semantic
interpretation of arbitrary Markdown links is outside the conversion.
Archived bytes are recoverable from the receipt or from a workspace backup.
The test fixture exercises artifact verification and external Vault conflict
paths. It does not exercise production user data, macOS, Windows, storage
power loss, non-cooperating editors, or downgrade to older binaries.
