# WorkItem editing and search verification

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-edit-search)。当前复测见[工程手册](../../docs/engineering.md)。

Verification host date November 27, 2026. Linux AArch64 with Rust 1.100.0.
Base commit `7eb4929060287b07d558c07cd341872c40a50a7e`.

## Behavior

`query --search` and `:work-search` build the same V1 `text` predicate.
Search matches a literal substring of the title or one tag after Unicode
lowercasing. It preserves internal spaces and orders equal titles by UUID.
The existing MCP query tool accepts the same predicate through `query_json`.

Enter opens the editor from the selected result row. Its original values,
UUID and revision come from that row. Save submits the changed properties
through `VaultCommands::patch_work_item`. The Vault writer checks the
revision and supported fields, reparses the complete candidate, and
compares its typed metadata and title before publishing. A conflict keeps
the draft open and refreshes the underlying query.

## Verification

| Command | Result |
| --- | --- |
| `cargo xtask check` | Exit 0. Formatting, Clippy with warnings denied, and 788 tests passed. |
| `cargo test --locked -p mcbtodo-application --test work_query` | Exit 0. Five tests, including literal punctuation, Unicode casing and encoding, and the UTF-8 byte limit. |
| `cargo test --locked -p mcbtodo-vault --test persistence property_patch` | Exit 0. Two tests cover all-or-nothing validation, stale revision, unsupported fields, archived items, and exact-byte preservation of unrelated content in a v1 WorkUnit. |
| `cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-xtask` | Exit 0 with Cargo offline. |
| `cargo xtask smoke-work-query` | Exit 0 with real PTYs and CLI subprocesses. |
| `cargo xtask agent validate` | Exit 0. |
| `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | Exit 0. |
| `git diff --check` | Exit 0. |
| `git status --porcelain=v1 --ignored -- examples/vault tests/fixtures/workitem-query` | Empty output. |

[PTY and CLI output](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-edit-search/smoke-work-query.log) · [Workspace and focused test output](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-edit-search/workspace-check.log)

The smoke used temporary HOME and Vault copies for both external and
default Daemon routes. It compared ordered CLI and PTY UUIDs for
case-insensitive title and Chinese tag matches, preserved repeated
spaces, and queried a string found only in the Markdown body. It used `/`
to start a search from another query, edited all seven native form fields
in one save, verified the new query values and retained body, and
reopened the changed item in a fresh monochrome 28×6 PTY.

A competing CLI edit changed tags while the PTY held a draft. Saving
reported the conflict and displayed the draft. Reopening the refreshed
record displayed the winning tags. Both routes also exercised a v1 Task
title edit and rejected an unsupported combined patch without a partial
write. A handwritten deadline with additional YAML metadata was kept
byte-for-byte when the form tried to replace it. The draft stayed open.
Stopping the Daemon during editing produced an explicit offline error
and preserved the draft and saved Markdown.

The logs contain excerpts captured from this run. Multi-select, batch
editing and moves are tracked in the next slice.
