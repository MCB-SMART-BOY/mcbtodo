# Phase 3 Modal Keymap and Command Hints acceptance

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap)。当前复测见[工程手册](../../docs/engineering.md)。

Verified on November 29, 2026 on Linux AArch64 with rustc and Cargo 1.100.0.
The fixed local implementation candidate commit
`4dd4a684829b890f6de85a75f0bafcd9f35a8241` and its tree
`e023a14119c730b4ad02bbbc429659a01841c40d` are on local branch
`MCB-SMART-BOY/tui-modal-keymap-phase3`.

## A. Completed Work

Built directly on top of the Phase 3 Proposal Command Registry acceptance
baseline (`b443fb7` / `90d14f6`), this slice delivers the §12.5–12.6 modal
keymap compiler, expanded shared command dispatch, §18 Normal Mode single-key
native WorkItem completion, dynamic context-aware help and footers, and the
toggleable Command Palette:

- **Shared command dispatch**: Migrated common TUI commands alongside the five
  Proposal commands into `crates/tui/src/tui/registry.rs`, covering global app
  actions (`app.quit`, `workspace.reload`, `document.edit`, `help.open`,
  `settings.open`, `deadline.edit`, `date.today`, `picker.search`,
  `mode.select`, `command.open`), menu roots (`menu.space`, `menu.views`,
  `menu.create`, `menu.time`), directional navigation (`navigation.left`,
  `navigation.right`, `navigation.up`, `navigation.down`), all 9 views
  (`view.*`), all 8 creation entries (`create.*`), all 4 timer commands
  (`timer.*`), and Outline native WorkItem actions (`work.complete`,
  `work.reopen`, `work.cancel`, `work.evidence`).
- **Explicit modal resolution & conflict diagnostics**: Added
  `crates/tui/src/tui/keymap/modal.rs` compiling layered bindings for
  `Normal` and `Select` modes across main views and sub-contexts (`month`,
  `week`, `day`, `agenda`, `outline`, `graph`, `timeline`, `workflow`, `inbox`,
  `space`, `views`, `create`, `time`, `proposal-list`, `proposal-detail`,
  `work-query`, `saved-views`). Supports 1–8 stroke whitespace-separated
  sequences, Unicode keys, same-layer command swaps, live pending-prefix hints,
  clean `Esc` cancellation, `Unbound sequence ...` miss reporting, and exact
  diagnostics for prefix conflicts, duplicates, reserved keys, unknown IDs,
  and protected `[keys.insert]` / `[keys.command]` tables.
- **§18 Normal Mode single-key completion**: On an active native WorkItem row
  in Outline, pressing the default key `c` (or custom key `C` via
  `[keys.normal.outline]`) dispatches `work.complete` through the existing
  status writer (`VaultCommands::set_work_item_status` on local Vaults and
  `daemon_client::set_work_item_status` on isolated Daemons) with the observed
  UUID and revision. Stale screens after an external write fail with a revision
  conflict and zero extra writes; repeated key presses (`cc` / `CC` or held
  `Repeat`) are rejected with zero extra writes. During Daemon background
  `OutlineLoading` refreshes, `ScreenData::load` retains the last displayed
  `WorkFocus` on the main Outline screen so Daemon revision checks enforce
  exact stale-screen rejection without spurious focus loss, while open `F4`/`F5`
  `CommandMenu` anchors still invalidate immediately on refresh.
- **Local input ownership**: Forms (`CreateForm`, `Deadline`, `TimeBlock`,
  `Settings`, WorkItem edit), pickers (`Picker`, `InboxProject`), confirmation
  dialogs (`GraphEdit`, WorkItem batch, `Workflow` confirmation, proposal
  `apply` confirmation), and the `:` prompt retain full local input state.
- **Unified discovery surfaces**: Space/Views/Create/Time menus, `F4` Context
  actions (Proposals and Outline WorkItems), toggleable `F5` Command Palette
  (`palette = true|false`), dynamic Help (`?`), footer hints, and `:` aliases
  share the same command descriptors, eligibility checks, live binding
  projection, and anchor revalidation (rejecting stale selections or Vault
  reloads with zero writes).
- **Legacy compatibility & documentation**: Existing flat `[keys]` files
  continue to load, run, and edit in `Settings -> F2 Keyboard` (preserving
  `palette = false` on save). Modal configs display a read-only notice in
  Keyboard settings, refuse destructive legacy overwrite on `Enter`, live-apply
  edits on `F5` reload, and surface exact parse/conflict diagnostics while
  leaving invalid files untouched on `Esc`. `README.md`, `docs/tui-design.md`,
  `docs/architecture.md`, and `.agents/workflows/tui.md` document legacy
  reading, continued use, and explicit conversion to modal tables.

## §18 Single-Key Completion & Dual-Route Real PTY Matrix

For joint candidate replay (combining this modal keymap candidate with the
separate completion-history commit `413f2f35804ede33fa3965566e23116a57858fbd`
in `task_72d5997d47fa` / `#59`):

- **Default Normal Mode completion key**: `c` — built-in default in
  `crates/tui/src/tui/keymap/modal.rs` (`defaults()`, `KeyScope::View(View::Outline)`
  binds `Char('c') -> CommandId::WorkComplete` when unclaimed; no `keymap.toml`
  required).
- **Custom Normal Mode completion key**: `C` — configured via
  `[keys.normal.outline]` in [keymap.toml](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/keymap.toml) (keeps `q` as
  `app.quit`, `Space c w` as WorkItem capture, and `:work-item ...` intact so
  joint Case 1 replay scripts can reuse it directly):

```toml
palette = true

[keys.normal]
"z w" = "view.week"
"z d" = "view.day"
"z m" = "view.month"
"帮" = "help.open"

[keys.normal.space]
o = "menu.views"

[keys.normal.outline]
C = "work.complete"

[keys.select.month]
"z w" = "view.agenda"
```

- **Tested binaries** (built from commit `4dd4a684829b890f6de85a75f0bafcd9f35a8241`):
  - `target/debug/mcbtodo`: `f901e5dfab9e5686260482bf3ed52c227513957f1fca5538c0684457004fdbe4`
  - `target/debug/mcbtodo-daemon`: `2e7ca8b54776f35620087db83eb8e0eeec17ab5fcd8d344725d03d9a2c53025f`
- **Command & exit code**:
  `env TMPDIR=/tmp evidence/phase3-modal-keymap/replay.sh target/debug/mcbtodo target/debug/mcbtodo-daemon`
  -> exit `0` ([pty-replay.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/pty-replay.log), [dual-route-matrix.tsv](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/dual-route-matrix.tsv), raw captures `/tmp/mcbtodo-modal-pty.im2NPWXS/`).
- **Deterministic in-memory counterpart**:
  `tui::registry::tests::stale_screen_single_key_completion_rejects_without_writing_and_recovers_after_reload`
  in `crates/tui/src/tui/registry.rs` (passed in [workspace-check.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/workspace-check.log)).

### 2×2 Dual-Route Real PTY Matrix (Normal Mode, Outline)

| Case | Route & Theme | Key & Config Source | WorkItem UUID | Observed Rev (`18-before`) | External Edit / Post-Stale Rev (`20-after-stale`, `todo`, `30 min`, SHA-256 unchanged) | Completed / Post-Repeat Rev (`22-after` == `24-repeat`, `completed`, SHA-256 unchanged) | Exits |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `default` | Independent local Vault (`NO_COLOR=1`) | `c` (built-in default, no `keymap.toml`) | `aaf44215-6e39-4f42-b1f3-07ead56282bd` | `63fd8e05…7d4623e` | `732cb585…dbd45026` (`WorkItem update failed`, 0 writes) | `2b562415…83449429` (`already completed or cancelled`, 0 writes) | all `0` |
| `custom` | Independent local Vault (`high-contrast`) | `C` ([keymap.toml](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/keymap.toml)) | `f6277047-657f-49f6-82c6-10d87d6a0358` | `b9d57a33…af4b3405` | `2fbc0d4f…19888c3f` (`WorkItem update failed`, 0 writes) | `6387760e…19be8381` (`already completed or cancelled`, 0 writes) | all `0` |
| `default-daemon` | Isolated Daemon (`NO_COLOR=1`) | `c` (built-in default, no `keymap.toml`) | `7cd85a7b-9613-49cb-aa24-91ec57ea0734` | `f07ad74b…206f58f8` | `4ff47b0f…0cda71ea` (`WorkItem update failed`, 0 writes) | `272ae893…83840e8a` (`already completed or cancelled`, 0 writes) | all `0` |
| `custom-daemon` | Isolated Daemon (`high-contrast`) | `C` ([keymap.toml](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/keymap.toml)) | `0f8e5f3f-0513-42a1-b1bb-e94e587eb071` | `0a024fdb…94d204a9` | `6f99c272…d9bc8894` (`WorkItem update failed`, 0 writes) | `e63f1cd2…00469385` (`already completed or cancelled`, 0 writes) | all `0` |

Full 64-hex revision and SHA-256 digests are recorded in [dual-route-matrix.tsv](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/dual-route-matrix.tsv).

- **Joint Case 1 replay invocation** (with `case1-modal-replay/replay.sh` in `#59`):
  - Default key: `"$replay" <candidate-bin-dir> <phase2-bin-dir> <preflight-bin-dir> c`
  - Custom key: `"$replay" <candidate-bin-dir> <phase2-bin-dir> <preflight-bin-dir> C evidence/phase3-modal-keymap/keymap.toml`

## B. Changed Files

- Implementation & tests:
  - `crates/tui/src/tui/keymap/modal.rs` (new): modal keymap compiler, layer
    merging, conflict/reserved validation, sequence resolver, and surface label
    projection.
  - `crates/tui/src/tui/keymap.rs`: hybrid legacy/modal TOML parsing, `palette`
    opt-out, modal `workflow_confirmation_key` fallback, and unit tests.
  - `crates/tui/src/tui/registry.rs`: expanded `CommandId` descriptors,
    `CommandMenu` (shared by `F4` Context actions and `F5` Command Palette),
    WorkItem anchor revalidation, and modal/palette/settings/WorkItem/stale
    single-key tests.
  - `crates/tui/src/tui/command.rs`: delegates migrated aliases to the shared
    registry while preserving parameterized command parsers and usage errors.
  - `crates/tui/src/tui/mod.rs`, `crates/tui/src/tui/screen_data.rs`,
    `crates/tui/src/tui/screen_model.rs`,
    `crates/tui/src/tui/screen_model/shortcuts.rs`,
    `crates/tui/src/tui/render.rs`, `crates/tui/src/tui/settings.rs`,
    `crates/tui/src/tui/workspace.rs`, `crates/tui/src/tui/daemon_views.rs`:
    unified modal key resolution, `CommandMenu` rendering (including narrow
    right-aligned Palette query), dynamic Help & Time/Main footers, conflict
    diagnostic surfacing in `Settings -> F2`, zero-I/O cached Outline focus,
    and Daemon `OutlineLoading` focus retention.
- Documentation & repeatable PTY fixture:
  - `README.md`, `docs/tui-design.md`, `docs/architecture.md`,
    `.agents/workflows/tui.md`
  - [Sample modal keymap](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/keymap.toml) and [Repeatable PTY script](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/replay.sh)

## C. Invariants Preserved

- Existing `[keys]` flat format, Space normalization priority, Unicode
  overrides, Graph reserved-key protection, and `Ctrl+C` exit priority remain
  intact.
- Forms, pickers, confirmations, and `:` prompt never leak text characters
  (including remapped/swapped keys `c`, `C`, `z`, `q`, `r`, `帮`, `F4`, `F5`)
  into modal command dispatch.
- Normal Mode single-key completion (`c` / `C`) always passes the observed
  UUID and revision to the existing local Vault or Daemon status writer.
  External writes prior to completion reject the stale revision with byte-exact
  Markdown files preserved on disk; repeated presses (`cc` / `CC` and held
  `Repeat`) produce zero extra writes.
- Proposal queue locking, exact reviewed `Rc<Proposal>` identity checks,
  `apply` typed confirmation, and WorkItem UUID + revision checks remain at
  the session/Application boundary; changing selection or reloading the Vault
  while `F4` or `F5` is open fails anchor revalidation with zero writes.
- Main Outline footer retains `jk move  g Graph` alongside `c complete` on
  active native WorkItems, and Time menu retains `Esc  b block  i/s/p/x` at
  24×5 monochrome.

## D. Validation

All checks ran against candidate commit
`4dd4a684829b890f6de85a75f0bafcd9f35a8241` (`MCB-SMART-BOY/tui-modal-keymap-phase3`).
PTY runs use disposable temporary homes, independent Vaults, isolated Daemons,
and private tmux sockets under `TMPDIR=/tmp`.

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` and `git diff --check` | Pass. [Auxiliary log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/auxiliary-checks.log) |
| `cargo xtask agent validate` | Pass (`agent registry valid`). [Auxiliary log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/auxiliary-checks.log) |
| `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` | Pass: 837 passed, 0 failed, 0 ignored, plus warning-denied Clippy. [Workspace log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/workspace-check.log) |
| `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | Pass (`Vault is valid (Asia/Shanghai)`). [Auxiliary log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/auxiliary-checks.log) |
| `cargo build --locked --workspace --bins` | Pass. [Auxiliary log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/auxiliary-checks.log) |
| `env TMPDIR=/tmp setsid -w cargo xtask smoke --bin-dir target/debug --sandbox </dev/null` | Pass: standalone & Daemon-connected PTYs, Proposal registry `F4`, WorkItem lifecycle, and Bubblewrap/Nushell sandbox. [Smoke log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/smoke-sandbox.log) |
| `env TMPDIR=/tmp evidence/phase3-modal-keymap/replay.sh target/debug/mcbtodo target/debug/mcbtodo-daemon` | Pass across all 10 real PTY scenarios: default (`c`, `NO_COLOR`) and custom (`C`, high-contrast) on **both independent local Vault and isolated Daemon** (including external CLI rewrite + stale-screen single-key rejection with byte-exact SHA-256 preservation, refreshed completion, and repeat-press idempotency), command swap (`q`<->`r`), multi-key sequences (`z w`/`z d`/`z m`, `Esc` cancel, `z x` miss), `Select/month` override & Unicode `帮` dynamic Help, Insert isolation, real proposal confirmation & cancellation (`提案 Café`), legacy `[keys]` compatibility, `28×6` narrow `NO_COLOR` Palette/Views, prefix conflict diagnostic with byte-exact file preservation, and `palette = false` opt-out. [PTY log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/pty-replay.log) |

Exit status summary: [status.tsv](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-modal-keymap/status.tsv).

## E. Capability Status

- **Verified** (Linux AArch64): Modal keymap (`Normal`/`Select` layered tables,
  1–8 stroke sequences, swaps, context overrides, conflict diagnostics),
  §18 Normal Mode single-key completion (`c` default and `C` custom) with
  stale-screen rejection and repeat-press idempotency across independent local
  Vaults and isolated Daemons, `Insert`/`Command`/form/picker/confirmation
  input isolation, expanded shared Command Registry dispatch, dynamic Help &
  footers, `F4` Context actions, toggleable `F5` Command Palette
  (`palette = true|false`), legacy `[keys]` compatibility, Unicode,
  `28×6`/`24×5` narrow layouts, high-contrast and `NO_COLOR` output, and real
  PTY proposal confirmation/cancellation.
- **Planned**: Joint Case 1 replay with completion history
  (`413f2f35804ede33fa3965566e23116a57858fbd`) once merged in `task_72d5997d47fa`,
  native macOS and Windows terminal PTY verification, interactive in-TUI editor
  for multi-key modal tables, and remaining parameterized command families
  (`:work-query`, `:saved-view`, `:work-batch`, `:workflow`, `:graph`
  arguments).

## F. Remaining Risks

- Interactive editing of multi-key modal tables remains file-based
  (`keymap.toml` + `F5` live reload in `Settings -> F2`), while `Settings -> F2`
  direct key capture stays scoped to legacy single-character `[keys]`.
- Native macOS and Windows terminal rendering and key encoding are not verified
  on this Linux AArch64 host.
- Terminal emulators or multiplexers that coalesce back-to-back `Esc` bytes
  require distinct key presses when exiting nested menus, as reflected in the
  repeatable PTY script.

## G. Next Milestone

Merge this verified Modal Keymap candidate (`4dd4a68`) with the completion
history candidate (`413f2f35804ede33fa3965566e23116a57858fbd`) and multi-pane
work in `task_72d5997d47fa`, then run Chief's joint `case1-modal-replay/replay.sh`
for default `c` and custom `C` + `evidence/phase3-modal-keymap/keymap.toml`
alongside `evidence/phase3-modal-keymap/replay.sh` and `cargo xtask smoke --sandbox`.
