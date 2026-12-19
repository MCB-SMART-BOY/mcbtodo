# WorkItem batch operations, structural moves, and recovery verification

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-batch-move-recovery)。当前复测见[工程手册](../../docs/engineering.md)。

Verification host date November 28, 2026. Linux AArch64 with Rust 1.100.0.
Base commit `49437745fd59c3d5e91279e84f9830d839a7c038`.

## Behavior

`mcbtodo_application::work_item_batch` binds 1–16 selected target UUIDs to
their observed query page digest(s), revisions, direct parent links, and
effective Projects—supporting both single-page (`Selection::from_page`) and
cross-filter (`MarkedTarget::from_page` + `Selection::from_marked` /
`Selection::from_pages`) selections without rerunning queries or silently
replacing an observed revision. In the TUI query workspace, marks persist
across filter switches and reloads with their original observed revisions,
display visible total and hidden mark counts (`N marked (M hidden)`), and
provide explicit `c` and `:work-batch clear` clearing controls. CLI
`batch-preview` accepts one or more `--query-page` files (up to 16, each capped
at 32 KiB compact JSON) and rejects conflicting revisions for the same UUID
across pages.

Preview loads a read-only Vault snapshot without acquiring the writer lock,
validates every target, and computes an approval digest bound to the canonical
Vault root, page digest, review rows, and guard revisions (targets, completion
prerequisites, and—for moves—the full hierarchy and Project set). Confirmation
runs through `VaultCommands::commit_work_item_batch` locally for explicit
external Vaults and over additive Daemon IPC (`PreviewWorkItemBatch` /
`CommitWorkItemBatch`) using the existing writer lock (nonblocking on the
Daemon path, reporting `Conflict` when busy). Any preflight mismatch returns
`BatchCommit::Rejected` with zero files written. Once preflight succeeds, Vault
publishes independent atomic replacements as a valid prefix, stops on the first
failure or unconfirmed directory sync, and reports per-UUID `published`,
`unchanged`, `published_unconfirmed`, `failed`, or `skipped` dispositions for
safe refresh and retry. Status changes and recovery reuse Phase 1 lifecycle and
dependency completion rules without duplicating them: `completed` and
`cancelled` native WorkItems reopen to `todo` while preserving UUID, links,
`workflow_revision`, recorded `evidence`, and Markdown body; `archived` remains
read-only.

## Verification

| Command | Result |
| --- | --- |
| `cargo xtask check` | Exit 0. Formatting, Clippy with warnings denied, and 800 tests passed. |
| `cargo test --locked -p mcbtodo-application --test work_item_batch` | Exit 0. Five integration tests covering single-page and cross-filter selection binding (rejecting conflicting cross-page revisions and page overflow, rejecting external edits to hidden targets with zero writes, and publishing across disjoint filters), mixed v1/v2 batch patches, Phase 1 lifecycle/dependency order, recovery preserving UUID/references/Evidence/body, move hierarchy/cycle/ownership/descendant checks, identity conflict, cross-vault replay, tampered approvals, and unchanged no-ops. |
| `cargo test --locked -p mcbtodo-vault --lib persistence::work_item_batch` | Exit 0. Three unit tests covering mid-batch failure prefix stop + disk parity + fresh retry, `PublishedButNotSynced` stop + `Skipped` tail, and busy nonblocking writer lock (`WouldBlock`) with zero writes. |
| `cargo test --locked -p mcbtodo-tui --lib tui::work_item_batch` | Exit 0. Four unit tests covering `:work-batch` command parsing (including `clear`), conflict/success/stopped receipt rendering, single-page 28×6 monochrome mark/preview/cancel/confirm parity with disk, and cross-filter hidden-mark visibility (`1 marked (1 hidden)`, `c clear`), revision immutability after external edit/reload, and explicit clearing. |
| `cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-xtask` | Exit 0. |
| `setsid -w cargo xtask smoke-work-query` | Exit 0 with real PTYs and CLI subprocesses on isolated temporary HOME and Vault copies (external + Daemon routes). |
| `cargo xtask agent validate` | Exit 0. |
| `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | Exit 0. |
| `git diff --check` | Exit 0. |
| `git status --porcelain=v1 --ignored -- examples/vault tests/fixtures/workitem-query` | Empty output. |

[PTY and CLI output](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-batch-move-recovery/smoke-work-query.log) · [Workspace and focused test output](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-batch-move-recovery/workspace-check.log)

On both external and Daemon routes against copies of the mixed fixture, the
smoke verified:
- CLI rejection of an unsupported mixed patch (exit 1, `approval: null`, zero writes), single-page and cross-filter (`--query-page page-a.json --query-page page-b.json`) previews in display order with zero writes.
- TUI `Space` marking (`[x]`, `2 marked`), `:work-batch patch` preview displaying both UUIDs, field diffs, and displayed/proposed revisions with zero writes, and `Esc` cancellation (`Batch cancelled · no selected documents written`) preserving marks and disk bytes.
- Cross-filter multi-select in the same query workspace: marking `46000000-0000-4000-8000-00000000000a` under Filter A (`work-search Past date`), switching to disjoint Filter B (`work-search Across midnight`, `46000000-0000-4000-8000-00000000000c`), verifying visible `1 marked (1 hidden)` / `2 marked (1 hidden)` and `c clear`, previewing both UUIDs with original observed revisions and diffs, externally editing hidden item A so confirmation returns `Batch conflict` with zero writes, clearing marks via `c`, then re-marking across A/B and publishing both (retaining the external tags on A and setting `priority: high` on both A and B).
- Concurrent CLI edit winning over an open TUI preview and saved CLI preview: both PTY (`Batch conflict · no selected documents written`) and CLI (`result: "rejected"`, exit 1) displayed displayed vs. current revisions and wrote zero files; fresh query + retry published both v1 Task and v2 WorkItem while preserving `mcbtodo.task/v1` and the winning concurrent tags.
- Structural move rejection on parent cycles and wrong Project UUIDs with zero writes; TUI subtree move to `independent` displaying `1 descendants change Project or depth`, updating child inherited Project to `null` without modifying child file bytes; and CLI move under the Project.
- Recovery via TUI `:work-batch restore` (`completed -> todo`) and CLI (`cancelled -> todo`), preserving UUID, `depends_on`, `evidence`, and Markdown body byte-exact, rejecting mutating changes to an `archived` item with zero writes, and displaying the persisted recovered status (`Todo · blocked (1)`) on reopening a fresh PTY.
