# WorkItem v1 → v2 migration preview acceptance

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-migration-preview)。当前复测见[工程手册](../../docs/engineering.md)。

Run on 2026-11-25 in the local Orca branch
`MCB-SMART-BOY/workitem-migration-preview` on Linux AArch64, using Rust
1.100.0 and Bun 1.4.5. The integration run used disposable Vaults,
temporary workspace state, and fixture daemon processes with private sockets.

## Fixed inputs

| Input | Revision or digest |
| --- | --- |
| Item #29 estimate and planning base | `613fd5899b13124b5cbd05815e898be0de810d16` |
| Accepted item #34 patch SHA-256 | `2577cf413e271a836d78b615176821db2bba8a0a61a3166bd56f114c21513e4d` |
| Accepted unified reader tree | `1fe9e74389d365e722a839d3df31d563686d0b98` |
| Local accepted parent commit | `5bc5776067da9f038312dcb7fd4cdc19be03b620` |
| Item #31 mixed and conflict fixture archive commit | `0d5c8abb7f799d020a4130c0a67f9cb470add1cc` |
| Item 3 history fixture commit | `cf7c89cf11ed30da95a7db3260cf841f3da0489b` |

The fixture was prepared with the accepted parent's `mcbtodo` and
`mcbtodo-daemon` binaries. The same prepared snapshot was queried by both
builds. `revisions.txt` and `candidate-identity.txt` record the input and
delivery identities in the local evidence directory.

## Results

| Check | Result |
| --- | --- |
| Run `vault work-item migration-preview --json` twice against the fixed mixed Vault | Both exited `0` with identical JSON bytes. The nine v1 rows sorted by UUID contained two `previewable` and seven `blocked` rows. Native v2 rows appeared in mixed queries only. |
| Compare reported data to the original Markdown files | UUID, schema, SHA-256 revision, title, exact body and relative source path matched. Field checks covered Project, parent, child, prerequisite, dependent, recurrence and occurrence links, status, priority, tags, estimates, deadlines, active periods and schedule blocks. The CLI fixture checked an ordered busy/free block pair and two Evidence references, including when the binding field was removed. |
| Compare baseline and candidate reads | Mixed CLI list results, Outline, Graph, calendar and MCP reads matched, including `list_projects`, `list_tasks`, `list_work_units`, `list_inbox`, `calendar_day`, `list_work_items` and `get_work_item`. The mixed MCP list and get payloads matched CLI rows. |
| Check the comprehensive workflow history | The fixture reported published revision `8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9` and run `40000000-0000-4000-8000-000000000031`. Capture verified six traversal steps and the saved artifact, including Evidence at step 5. The journal's completion event, device origin, sequence and observed digest matched the existing completion query. The preview's resulting digest matched the completed document. The proposal target and expected digest matched the original WorkUnit. These captures matched after preview and backup/restore. |
| Deliver a completion trigger in a disposable workspace | The fixture daemon advanced the rule cursor to `2` and recorded one receipt. Its event UUID matched the new journal entry. Rule, cursor, receipt and run identity matched after preview, backup/restore and daemon reopen. |
| Check conflicts and legacy relationships | An occupied target reported its actual path and occupant UUID. Recurrence and occurrences returned their rule or identity, with related UUIDs. Unknown front matter returned JSON Pointers. A linked v1 Reminder and legacy inbound children or dependents surfaced review issues. A zero v1 estimate surfaced a v2 field incompatibility. These previews exited `0` with blockers. A plain legacy root with no blockers was `previewable`. |
| Check invalid or unsettled snapshots | A missing dependency and a corrupt completion journal each exited `1`, with empty stdout and a diagnostic on stderr. A prepared journal intent exited `0`, appeared in the report and blocked every legacy row. |
| Check state and bytes | The verifier compared directory entries, symlink targets and every file's SHA-256 before and after successful and failed previews. The whole mixed workspace, including the runtime stores, matched before and after preview. The restored Vault matched its source excluding the live Vault lock file. The original and restored snapshots produced identical preview JSON. |

## Reproduction and logs

`verify.mjs` accepts the extracted item #31 fixture directory with the
item 3 history fixture, the accepted-parent binary directory and the
candidate binary directory. It prepares its own temporary workspace.

```sh
bun evidence/workitem-migration-preview/verify.mjs "$fixture" "$baseline_bin" "$candidate_bin"
cargo build --locked -p mcbtodo -p mcbtodo-daemon
cargo test --locked -p mcbtodo --test cli work_item_migration_preview_preserves_bytes_and_identifies_loss
cargo xtask check
cargo xtask agent validate
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
cargo fmt --all -- --check
git diff --check
```

All final commands exited `0`. The workspace check reported 766 passing
tests. The local evidence directory contains
`acceptance.log` with CLI/MCP output, per-invocation exits, before/after tree
hashes and trigger progress, plus `check.log`, individual command logs and
`exit-codes.txt`. Earlier verifier attempts stopped on assumptions about
nullable fields and the proposal JSON shape. The final run used the
corrected comparisons.

## Compatibility scope

The preview operates on a fixed, quiescent Vault. `previewable` describes
the row's mapping and known Vault references. Review workspace records
before any conversion. Preserve the completion journal and source revisions
along with published Workflow revisions and authorization state, run and
Evidence artifacts, trigger rules and receipts, proposal revisions, and
focus and timer references. `workspace_checks_required` lists the stores
that need separate verification. The preview leaves these stores closed.
External Markdown links, unrecognized custom relationships, live
multi-writer snapshots, older binary downgrade compatibility and an
eventual migration apply are outside this acceptance run.
