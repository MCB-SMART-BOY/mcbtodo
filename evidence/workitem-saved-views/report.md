# Persistent Saved Views verification

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-saved-views)。当前复测见[工程手册](../../docs/engineering.md)。

November 27, 2026. Linux AArch64, Rust and Cargo 1.100.0.
Base commit `aec9d7c8e69e50e9b847274d851170ffbc2affbe`.

## A. Completed work

The CLI can list, create, query, update, and remove named definitions by
stable ID. The TUI can pick a definition, reopen it by ID, save an active
query, create a query from JSON, and update or remove a custom definition.
Both resolve the same checked catalog and send the V1 AST through the
existing query path. Five built-in IDs remain available even when the
custom catalog cannot be read. Relative date predicates use the request's
query clock, and a filter for a missing Project UUID returns an empty page.

## B. Changed files

- The Application query owns AST validation and export. The shared client
  catalog validates IDs and definitions. Platform owns the config path,
  read checks and atomic publication.
- The CLI wires `saved-view` and `query --view`. The TUI wires `:saved-view`
  into the command prompt, picker and existing query panel.
- The focused client integration tests and `smoke-work-query` cover the
  persistence and adapter behavior. Usage, architecture, TUI and storage
  documents describe the new contract.

## C. Invariants verified

- The mixed Vault contains native v2 WorkItems, legacy v1 Task and WorkUnit,
  and unrelated documents. At `2026-11-24T15:30:00Z` in `Asia/Shanghai`,
  local and Daemon CLI returned identical JSON for the saved and direct
  definitions. Real PTYs rendered the same UUID sequence and group
  headings. A second query verified null estimates and priority grouping.
- The PTY saved a query, exited, and reopened it in a fresh session through
  a 28×6 `NO_COLOR` picker. A CLI rename during an open TUI session caused
  the TUI update to fail and left the winning bytes intact. Reopening the
  ID allowed an update and subsequent removal.
- A saved `today` query produced different expected rows as the clock moved
  from `15:30Z` to Shanghai midnight at `16:00Z`. A saved filter with a missing
  Project opened and produced an empty page through both adapters.
- Local and Daemon-connected CLI and PTY paths covered unknown IDs, unknown
  config fields, invalid layouts and ASTs, and unsafe config permissions.
  The focused test also covers duplicate definitions, reserved IDs, directory
  permissions, symlinks, additional hard links and the file-size limit.
- Two threads competed with captured snapshots while a reader repeatedly
  decoded the catalog. One writer won. Its full definition and the prior
  full definition were the only results observed by the reader. During
  development this test exposed a race where a reader's open descriptor
  could refer to an unlinked old inode. The checked read now accepts an
  open inode with zero links and continues to reject additional hard links.
- Both temporary Vault trees retained their starting file and directory
  digests. The proposal queue remained empty. The repository fixture and
  example paths were clean, including ignored files.

## D. Validation

| Command | Result |
| --- | --- |
| `cargo xtask check` | Exit 0. 785 tests passed, zero failures or ignored. |
| `cargo test --locked --offline -p mcbtodo-client --test saved_views` | Exit 0. Five focused tests passed. The concurrent reader/writer test passed 16 further isolated runs. |
| `cargo build --locked --offline -p mcbtodo -p mcbtodo-daemon` | Exit 0. |
| `cargo xtask smoke-work-query` | Exit 0. Actual CLI subprocesses and PTYs on both routes. |
| `cargo fmt --all -- --check` and `git diff --check` | Exit 0. |
| `cargo xtask agent validate` | Exit 0. |
| `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | Exit 0. |
| `git status --porcelain=v1 --ignored -- examples/vault tests/fixtures/workitem-query` | Empty output. |

[PTY and CLI output](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-saved-views/smoke-work-query.log) · [Workspace and focused test output](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workitem-saved-views/workspace-check.log)

The committed logs contain relevant output excerpts and the test counts.
Complete command logs from this run are under `/tmp/mcbtodo-saved-views-*.log`
on the verification host.

## E. Capability status

**Verified** on Linux AArch64 for shared catalog CRUD, frozen and relative
queries, local and Daemon routes, list and single-level grouped layouts,
and compact monochrome navigation. **Planned** layouts such as boards
have no current layout value.

## F. Remaining risks and scope

The writer lock coordinates application writers. An external editor can
ignore the lock and write between comparison and replacement. Saving
regenerates the TOML, so comments and formatting may change. This device's
catalog is outside the current backup inventory. Native macOS and Windows
runtime behavior was outside this Linux verification.

## G. Next milestone

For the separate editing slice, use typed patches and expected revisions.
Verify preservation of unrelated Markdown and fields, plus explicit
conflict behavior for stale revisions.
