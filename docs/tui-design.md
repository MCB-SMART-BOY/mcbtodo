# TUI design system

Start with the [film festival exercise](tui-daily.md#在影展中核对字幕) to see
the SQLite client in use. For a directory of Markdown files, use the
[standalone client](tui-daily.md#markdown-工作区). Both run inside `mcbtodo`.
The [command dispatcher](../apps/mcbtodo/src/lib.rs) chooses the session and
the [TUI library](../crates/tui/src/lib.rs) exports its entry points.

| If you are changing… | Follow the event through… | Check the result in… |
| --- | --- | --- |
| The SQLite board, windows or calendar | [`run_workspace_with_options`](../crates/tui/src/tui/desk.rs) and the window's SDK `Desk` | [The original scope and receipt](#sqlite-workspace) |
| What an Agent receives or who can approve a change | [The window worker](../crates/tui/src/tui/desk/windows.rs) and [the reviewed plan](../crates/tui/src/tui/review.rs) | [Dispatch and review](#decisions-in-a-terminal-window) and [recovery](#recovering-a-turn) |
| Markdown commands, forms or approvals | [`run_with_options`](../crates/tui/src/tui/session.rs) and [the command registry](../crates/tui/src/tui/registry.rs) | [The service or file revision](#markdown-workspace) |
| A narrow layout, selection or a label | [The active screen model](../crates/tui/src/tui/screen_model.rs) for Markdown or [the board renderer](../crates/tui/src/tui/desk/render.rs) for SQLite | [Rendered cells](#visual-hierarchy) and [terminal tests](#verification) |

## SQLite workspace

### Trace a completion

Create two work items in an empty SQLite workspace. Make the screening test
depend on the subtitle check. The work UUID identifies each item even when
the list changes order. A request ID locates a write receipt. A commit ID
identifies the change to undo.

| Action in this window | What F8 should show | What the service should report |
| --- | --- | --- |
| Add both items, then inspect the edge with F9 | `核对字幕` available, `全片试放` waiting | `why` names the subtitle UUID as a blocker |
| Select the subtitle check and press `x` once | The subtitle check is complete. The screening test can start and may now have focus. | The receipt reports one unlock. The test is still open. |
| Press `u` in the same scope before another edit | The check is available again. The test is waiting. | The earlier receipt still exists. The new commit restores the original blocker. |

With only those two additions and no other writers the sequence goes from
2 to 3 to 4. Reusing the completed CLI tutorial starts at 4 and ends at 6.
Check the root and generation as well as the sequence. Two workspaces can
have the same sequence number.

### Window, identity and selection

The terminal uses the same board data as Desktop. The UI keeps the page,
selection, search and drafts in memory. A serial worker handles requests
and refreshes. Daily lanes project active work, the calendar clips intervals
to local civil days, and the work list includes completed items. Inbox and
document reads use their own scope-bound requests. Drawing a frame never
queries the service.

The navigation rail and detail pane give way to the active view on smaller
terminals. A selected work UUID identifies the target across pages. The graph
tracks a second UUID for the highlighted relative. Enter follows that edge,
while F4 opens the central work for editing. The list projects the work
matching the current comparison. A filtered-out selection falls back to
the first visible row. The layered view advances each visible dependency
at least one column, including when a shorter route exists. Search and command choices use
the same routing and typed submissions as the keyboard.

Each terminal window has its own Desk, serial request queue, input state
and history. The active window alone receives keyboard and mouse events.
An account switch replaces the projection and checks the login through
the SDK. Only the worker of the original owner window can restore that
owner. Conversation drafts are keyed by author, scope and conversation.
Unsaved document edits remain in memory and block a change of account,
scope or closing that window until they are handled.

### Time and schedule identity

The calendar maps painted terminal cells to local days and UTC instants.
An ordinary drop on a previewed slot schedules a single item. The review
form handles changes of duration, ambiguous placement, due dates and
dependency risks. Parallel work and preference hours are advisory.
Both paths check the source revision, cursor, scope and access before
submitting. Ordered multi-selection uses the same draft operations as
Desktop. A preview changes no facts, creating a draft changes no live
schedule and each decision uses the reviewed proposal.

An appointment is identified by the work UUID and its original UTC
start and end. A clipped day cell keeps both endpoints, including for
continuations and repeated hours. The segment editor checks
the observed scope, user, session, board cursor, work revision, date,
timezone and draft proof on submission. Direct changes send the entire
preserved interval set through `Desk::set_segments`. In drafting mode
`Desk::draft_segment` binds the change to the selected original interval.
The explicit `:append` editor requires direct write access. Its free-slot
suggestions keep every existing interval busy.

Group shifts preserve local start times and elapsed durations. The preview
counts each interval against the shared plan limit and shows each change.
Selection of time changes is linked by work UUID. The comparison marks
only the exact intervals that a change would replace. Local execution
analysis counts unique peers and takes the union of their overlaps.

### Scoped reads and workspace selection

Use Ctrl+K for scoped lookup and the command palette for actions.
Search uses already-authorized projections and visible inbox and member
metadata. It only indexes revision-matched documents already opened in
that window. Neither a search nor a graph overlay sends anything to an
agent. Document graphs read authorized Markdown revisions asynchronously,
retaining extracted links for the active projection. Task execution,
attachments, tool approvals and plan decisions are separate actions.
A cross-workspace citation identifies an edge in its owning scope.
`Right::Citations` grants access to that directory. The destination
workspace checks its own permissions. Document revisions carry the
observed version through the SDK to preserve concurrent edits.

The terminal uses the SDK's directory discovery, copy review and root
verification. The owner can select the new copy only after preparation
and inspection. A secondary window cannot create a root or change the
device selection. Terminal and Desktop still use their own local chats.

### Decisions in a terminal window

Track one scope, work UUID and execution UUID through a handoff. A person
chooses the work, the allowed materials and the evidence required for
acceptance. A program can suggest a change, the reviewer can return its
result, and the account with decision rights can submit a plan. The task
can still be open after all three actions.

| Boundary | What the person sees | What the implementation checks |
| --- | --- | --- |
| Assignment | Executor and reviewer | Arrow keys move a candidate. Space applies it to the role. Saving roles never launches the program. Starting a job checks readiness, the home scope and the responsible account. |
| Chat | F1 shows the acting account, scope, chosen program, model when available, material and current input | Preview reads the current projection only. At dispatch, the worker checks recipient, access and attachment revisions again. Switching the program keeps the workspace identity. |
| Timed question | Ctrl+T opens the confirmation for the current question, work and selected skills. Esc returns to editing. | The window reserves the root, epoch, user, scope and conversation before recording a start. Cancellation can arrive between the start receipt and dispatch. |
| Background job | A separate instruction and one destination per work item | Ctrl+G leaves the chat draft in its window. The job receives the selected work and reviewed inputs. Its text result is visible to readers of that work. |
| Execution review | The initiating account can share a checked summary. The reviewer can accept or return the result. | A foreground `RunUpdate::Receive` records receipt. `RunUpdate::Deliver` shares the summary. Marking work complete is a separate action. |
| Plan decision | Selection, exact edits and the reverse diff for undo | Compare the current intent with the reviewed snapshot, including identity, proof, source, basis, selection, edits and issues. A changed translation or advisory overlap alone preserves a valid review. |

`ReviewedPlan::open` keeps the exact plan that opened the confirmation.
`permits` rechecks it with `same_plan_intent` immediately before submission.
A missing proof, a nil ID, an undone plan, no selection or any blocking
`PlanIssue` stops the action. An advisory `PlanConflict` can describe an
overlap without revealing work hidden by another scope. A stale row
location may lose its label, but it must never hide the issue itself.
Test both a new blocker under the same proof and a translated label with
unchanged intent.

The terminal keeps the connection selected in its own session. It does
not adopt the Desktop project selection. An interactive terminal program
takes over the TTY under the local owner's system account. No work or
composer text is pasted into it. See [agent programs](agent-programs.md)
for the execution environment of each protocol.

### Recovering a turn

The serial worker resets turn progress before it checks cancellation,
generation or attachments. For an acknowledged reply, the SDK exposes
that turn's result. Identical prompts in history cannot identify it.

- Before dispatch, keep the unsent input. Preserve any newer draft in
  the window. Opening F1 or pressing Enter in the preview sends nothing.
- After dispatch, a disconnect leaves the outcome unknown. A received
  reply can also be followed by a rejected draft or an unconfirmed
  finish. Keep these results separate and never enqueue the question
  again on Enter. The timer may still be running.
- Explicit recall uses the original input held by this window, removes
  the work-sharing option and omits attachments. Historical expanded
  material is read-only. Preview and submission both check the original
  recipient, including the account, session, workspace generation, scope,
  conversation, agent, model and service. Editing and reopening the chat
  retain that check. Enter, Ctrl+Enter and Ctrl+D must all pass the same
  guard before a send. Check Ctrl+T and Ctrl+G separately because they
  open reviews. Ctrl+U clears the recalled text and its recipient binding.
- Check a pending write by its original receipt. Reopen an unresolved
  plan in the original scope before deciding again. A confirmed write
  with a refresh or cleanup warning remains confirmed.

### Palette

The default palette uses graphite surfaces and mint accents when
`COLORTERM` advertises true color. Other terminals use ANSI colors.
Monochrome rendering retains selection markers and state symbols.

## Markdown workspace

On Linux, `mcbtodo tui --markdown` opens Workbench when the service owns
the default Markdown Vault. Esc returns to Day, where `:add` opens a command.
Here a daily edit has its own review and a separate `y` to save. Moving a
block by mouse opens the same review as moving it with the keyboard.
See [the complete edit sequence](tui-daily.md#从空库开始完成后跳到下一项).

### Load a view and keep its selection

In the default Linux session the service supplies projections. The session
polls for changes in the background. A reload, a change marker or a
reconnection invalidates the cache. Explicit external Vaults and non-Linux
sessions start with a validated local snapshot and watch the Markdown files.
Opening an editor resolves the UUID through the connected service or that
local snapshot. Operations that require the default service stay unavailable
in a local session.

[`ScreenModel::project`](../crates/tui/src/tui/screen_model.rs) converts
the active view's rows and interaction state into calendar cells, list
labels, graph edges and form data. [`render::draw`](../crates/tui/src/tui/render.rs)
takes that projection and a theme. It owns widget layout and some display
formatting. It has no Vault, mutable input state or keymap.

| View | Identity to preserve across reloads | Failure to test |
| --- | --- | --- |
| Day and Agenda | Original occurrence, its full span, visible date range and timezone | A moved or removed interval must never become a different preview. A new input cancels a pending wait. |
| Week and Month | The underlying document and the original span, including recurring events that start before the visible range | Keep day markers correct across midnight and the six-week month grid. Leave date navigation available after a query error. |
| Graph and [dependency inspector](tui-daily.md#查看依赖) | Central work, highlighted relative, direction and navigation history | An external completion changes `1 blocker` to `No blockers` without moving the center to the completed item. Discard older pages from a superseded read. |
| Outline, Inbox and Timeline | Selected document or capture and the context of the active form | A refresh cannot silently replace the work revision captured when a time-block picker opened. |

### Route commands and review changes

The [keymap](../crates/tui/src/tui/keymap.rs) resolves the current mode and
view. The command prompt, menu and shortcut handlers share typed commands.
Use the same binding for the action and its hint. At the main navigation
level F4 shows details and F5 refreshes. Shift+F4 and Shift+F5 open the
action menu and command palette. A modal can own those keys while open.

- **Daily edits and plans.** A preview binds the observed revision. If the
  service rejects a stale move, keep the original interval intact and let
  the user inspect the new state. In a shared plan, changing a selection
  saves the draft. Applying the selected rows and undoing a published
  plan each need their own review. Standalone daily undo has its own history.
- **Proposals.** `:proposals` opens the list. Open the detail before invoking
  approve or reject. Approval requires typing `apply`. Both decisions compare
  the reviewed record under the queue's writer lock. If the record changed,
  show the list again and require a fresh review.
- **Workflows.** Load the selected run, trace step and approval preview
  asynchronously. Ignore a late reply for another selection. Review the
  selected run again before the final confirmation. If `y` is a command or
  a prefix in Workflow, require a new Enter press to confirm.
- **Settings.** `:settings` captures the file contents. F2 edits keyboard
  overrides and F3 opens Agent routing. The writer compares the original
  text, including comments, before saving. On conflict, leave the draft
  visible. F5 replaces it only after a successful reload. A readable but
  invalid configuration can be replaced explicitly at startup. Esc leaves
  the file alone. A read error cannot safely be treated as an empty file.
  See [keyboard configuration](settings.md#自定义键位).

## Task and Project panes

In the standalone client, `:tasks` and `:projects` each keep their own
query, selected UUID, focused pane and scroll offsets. List preserves the
query's grouping. Tree organizes matches by Project and parent. Board
groups them by stored status. A replacement query runs asynchronously
while the user can still navigate. Only the latest reply may replace the
rows.

1. Start with a [saved view](workitem-query.md#saved-views) or
   [text search](workitem-query.md#文字搜索). Keep saved definitions separate
   from navigation. A property editor captures the UUID, revision and
   values the user saw. On conflict, refresh the query behind the draft.
2. Space marks up to 16 rows. Capture each revision and page digest at
   selection time. A filter change preserves marks and displays the count
   hidden by that filter. `:work-batch clear` explicitly clears them.
3. `:work-batch` shows the affected UUIDs, changed fields, descendants
   and revisions. Esc cancels with zero writes and keeps the marks. Enter
   submits the reviewed change. On success clear the marks and show the
   results by UUID. See [batch changes and moves](workitem-query.md#批量操作结构移动与恢复).
4. For an individual property or status change, bind its inverse to the
   revision returned by the write. In these panes `:undo` means WorkItem
   undo. The daily views use that command for a different history.

## Visual hierarchy

Keep the active selection, its status and the next safe action visible
when a terminal shrinks. The header identifies the view, date and timezone.
Focus and symbols distinguish the selected row from a blocked or completed
row. The footer shows the actual confirm and cancel keys for the current
mode.

- SQLite can hide its rail and open details separately. A graph's selected
  relation and its central work have different roles even in one column.
- A wide Markdown window can show Tree, List or Board and an inspector
  together. At 28×6, show the focused pane and one Board status column.
  Returning from the inspector restores the source pane and UUID.
- In a form, give the current field and recovery action priority over
  decoration. At 24×5 a workflow approval must still show the decision
  boundary. Verify alignment with Chinese text, clipped labels and a
  monochrome theme. [Theme tokens](../crates/tui/src/tui/theme.rs) keep
  emphasis and selection symbols available without color.

## Verification

From the matching repository root on Linux, use the current stable Rust
toolchain. The first command runs the crate tests. The second drives a
real pseudo-terminal with temporary homes and independent services.

```sh
cargo +stable test --locked -p mcbtodo-tui
cargo +stable xtask smoke tui
```

To check a specific release, put its `usr/bin` directory on `PATH` first.
Check the version and executable path before running the isolated service
test and the same journeys against that binary.

```sh
mcbtodo --version
MCB_MARKDOWN_TEST_BINARY="$(command -v mcbtodo)" \
  cargo +stable test --locked -p mcbtodo-tui \
  daily_work_focus_reminders_and_plans_share_an_isolated_daemon -- --ignored
cargo +stable xtask smoke tui --bin-dir "$(dirname "$(command -v mcbtodo)")"
```

| Change under test | Evidence to collect |
| --- | --- |
| [Question delivery](../crates/tui/src/tui/desk/attachments/delivery.rs) | Count calls to the temporary program. Preflight rejection must make zero calls. A dropped reply followed by recall, a recipient switch and Ctrl+D must leave the total at one. |
| [Timed execution](../crates/tui/src/tui/desk/items/tasks/tests.rs) | Read the actual timer after a rejected draft or a disconnect, independently of the message shown in chat. |
| [Agent selection](../crates/tui/src/tui/desk/connections/tests.rs) | Use the same local owner for Desktop and terminal. The terminal must decline both project review and a Desktop project selection. Opening an interactive terminal still needs confirmation. |
| [Terminal journeys](../xtask/src/journeys/tui.rs) | Confirm writes through the CLI after each action. Check that a returned `/done` stays text, a proposal can remain a draft, and undo restores the intended intervals. |
| [External Markdown change](tui-daily.md#复测) | Keep the inspector open while a second client completes a prerequisite. Check the original selection and the service's unlock result. |

Use the in-memory `TestBackend` for cell positions, styles, narrow forms
and resizing. A rendered success label cannot establish that a service
received exactly one write. The [architecture assessment](architecture-assessment.md)
records coverage for 0.2.3 on 2026-12-18. Use the checks above for this
version.
