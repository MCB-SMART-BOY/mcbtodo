# Phase 3 Proposal Command Registry acceptance

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-command-registry)。当前复测见[工程手册](../../docs/engineering.md)。

Verified on November 28, 2026 on Linux AArch64 with rustc and Cargo 1.100.0.
The implementation commit `90d14f6ffa1af8dd60c6e055ae9dfa473dfdbabd`
and its tree `f860fa5ff7d20349542a5b8df40c03e00c4bef1f` are on local
branch `MCB-SMART-BOY/tui-command-registry-phase3`.

## A. Phase 2 baseline and delivered slice

The candidate is a direct child of joint acceptance commit
`d86fb86530df2a21c259f31b3e8ff4241cf05d67`. The original registry candidate
`37d4592a23467505aee739da148a091224901903` was written against
`f20bdeaf584688ee862717ad5dcb58669cbc8566`. Comparing the actual sources
between those baselines showed that Phase 2 already had refresh failure
recovery and exact displayed `Rc<Proposal>` review binding. Joint acceptance
also added native WorkItem dependency edits across the TUI parser, dispatch,
session, Daemon workspace service, and IPC contract, as well as the Daemon
`QueryCache` generation and Vault identity fixes. The slice preserves those
paths. The application queue already owns the writer lock and checks the
full reviewed record. The new registry sits in the TUI above that boundary.

| Command ID | Existing input | F4 Proposal actions | Context and bound argument |
| --- | --- | --- | --- |
| `proposal.open` | `Space a`, `:proposal`, `:proposals` | | Open a list from an eligible view or prompt |
| `proposal.refresh` | `r`, `:proposal refresh` | Refresh proposals | List, including unavailable or empty |
| `proposal.review` | Enter, `:proposal review` | Review proposal | Available list with a selected UUID |
| `proposal.approve` | `a`, `:proposal approve` | Approve proposal | Displayed eligible snapshot, including Applying workflow publication |
| `proposal.reject` | `x`, `:proposal reject` | Reject proposal | Displayed Pending snapshot |

## B. Ownership and usage

The TUI registry owns the descriptors, exact alias matching, eligibility,
argument binding, key and hint projection, palette entries, and focus-anchor
validation. `State` maps successful evaluations to the existing TUI
`Action`s. The proposal and shortcut screen models use the same eligibility
and key bindings for presentation. The TUI renderer displays the F4 action
list. `xtask smoke` drives it through real Linux PTYs. README and TUI design
explain how to use the menu. The architecture and agent workflow record the
shared boundary.

The palette integration contract is `descriptors`, `available_entries`,
`CommandAnchor::capture`, and `State::activate_anchored_command`. An entry
retains its stable ID. Activation recomputes eligibility and checks the
captured view, context and workspace source. Review additionally requires
the same selected UUID. Decision commands additionally require the same
in-memory detail snapshot. Moving to a different row or replacing the
same-UUID detail invalidates the relevant entry.

## C. Compatibility and correctness

- Existing keymap TOML fields, Space normalization priority, Unicode
  overrides, fixed proposal overlay keys, aliases and parse errors retain
  coverage. The 100×30 Help test verifies that the remapped command key is
  still visible on the first page. The compact Help test verifies End and Esc.
- Table-based input checks cover Normal, Select, Insert and Command focus.
  Forms and confirmations retain input ownership. An out-of-context decision
  renders guidance without a queue action. Held decision keys and repeated
  menu Enter do not dispatch.
- The list recovery PTY hides stale rows and the review hint after an
  unrelated corrupt queue record, then reselects the same UUID on retry.
  The display anchor test replaces a detail while F4 is open and verifies
  the selection changed message with zero decision dispatch. The existing
  workspace tests exercise delayed Outline and Workflow responses and
  reminder response loss, including the no-replay behavior.
- The standalone F4 PTY uses an explicit fixture Vault, zero Daemon sockets,
  high-contrast colors and Unicode input. It observes a CJK and accented
  title and checks the terminal border color. The rejection receipt reports
  `rejected` with the same Vault path inventory and SHA-256 file digest map.
- The connected 28×8 monochrome PTY starts a disposable Daemon, navigates
  list and detail actions, and verifies that the F4 approval prompt appears
  before any Vault or queue update. After typing `apply`, an IPC Outline
  read returns the applied task. Queue decisions in both session types use
  the existing locked local queue. Workspace tests verify existing IPC wire
  compatibility, and the full smoke exercises disconnected and live reads.
- Six real PTY conflict cases replace a queued record after displaying it
  or during confirmation. Both keyboard and prompt decisions reject stale
  review snapshots. At 100×30 and 28×6 the Applying workflow recovery smoke
  checks exact published revision equality and verifies that rejection
  leaves the record and published revisions intact.

## D. Validation

The commands ran in the worktree against the implementation SHA above. PTY
cases use temporary home directories, fixture copies, and private sockets.
Use a short `TMPDIR` for Linux socket paths. `setsid -w` prevents the parent
controlling TTY size from overriding the child PTY dimensions.

| Command | Result |
| --- | --- |
| `cargo fmt --all -- --check` and `git diff --check` | Pass |
| `cargo xtask agent validate` | Pass. [Build and validation log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-command-registry/auxiliary-checks.log) |
| `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` | 829 passed, 0 failed, 0 ignored, plus warning-denied Clippy. [Workspace log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-command-registry/workspace-check.log) |
| `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` | Pass |
| `cargo build --locked --workspace --bins` | Pass |
| `env TMPDIR=/tmp setsid -w cargo xtask smoke --bin-dir target/debug --sandbox </dev/null` | Pass, including real PTY screens and Bubblewrap/Nushell sandbox. [Smoke log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-command-registry/smoke-sandbox.log) |
| `env TMPDIR=/tmp uv run --no-project <original-pty-script> "$PWD" target/debug` | Both standalone and connected PTYs passed at 100×30 and 28×6. [Replay log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-command-registry/pty-regression.log) |

The supplementary script was the original candidate's local
`~/.gemini/antigravity-cli/brain/ca77d0d0-9668-41f6-a45c-123cf60c97e4/scratch/pty_regression.py`.
The in-tree Rust smoke command is the reproducible acceptance entry point for
F4 and the underlying approval and rejection invariants. [Exit codes](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-command-registry/status.tsv)

## E. Capability status

**Verified** on Linux AArch64 for the Proposal registry, F4 actions, legacy
entry points, sandbox smoke and both TUI workspace paths. **Verified** by
in-memory tests for Palette entry filtering and anchor activation.
**Planned** for interactive Palette UI and expansion to other command families.

## F. Remaining verification

Native macOS and Windows terminal runs and Phase 3 scale benchmarks belong
to broader Phase 3 acceptance. This result covers the five Proposal commands.

## G. Next milestone

Connect a Palette surface to the tested entry projection and anchored
activation. Run the same compatibility checks and test keyboard discovery,
focus changes while the palette is open, and narrow-terminal rendering.
