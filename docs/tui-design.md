# TUI design system

For the user-facing steps, see [the terminal guide](tui-daily.md).
For a change to agent dispatch or approval, start with [the decision
points](#decisions-in-a-terminal-window) and reproduce the outcome using
[the verification paths](#verification). The SQLite and Markdown clients
have different input and commit paths.

## SQLite workspace

The terminal opens the same calendar board as Desktop with the terminal
session's identity and write receipts. A serial worker handles requests and
refreshes. The UI keeps the page, selection, search and drafts in memory.
Daily lanes project active work, the calendar clips intervals to local civil
days, and the work list includes completed items. Inbox and document reads
use their own scope-bound requests. Drawing a frame never queries the service.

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
Unsigned document edits remain in memory and block a change of account,
scope or closing that window until they are handled.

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
  retain that check. Clearing the composer discards the recalled text.
- Check a pending write by its original receipt. Reopen an unresolved
  plan in the original scope before deciding again. A confirmed write
  with a refresh or cleanup warning remains confirmed.

### Palette

The default palette uses graphite surfaces and mint accents when
`COLORTERM` advertises true color. Other terminals use ANSI colors.
Monochrome rendering retains selection markers and state symbols.

## Markdown workspace

The standalone Markdown client keeps its own history, focus timer,
reminders, calendar and workbench. Mouse targets bind to the displayed
time block. Dragging opens the same explicit review as keyboard moves.
A Day or Agenda command interrupted by an asynchronous refresh can
resume its preview only after the exact occurrence returns in the same
view, date range and timezone. New input cancels the wait. Confirmation
always requires another user action.
The weekly calendar uses a 42-day read window for the selected month.
The daemon owns delivery and changes, including plan acceptance.

The terminal session collects rows and form context for the active screen.
`ScreenModel::project` uses that in-memory data and the interaction state to
prepare calendar cells, agenda labels, graph views, timelines and picker rows.
`render::draw` consumes the projection and a `Theme`. Day maps the active entry to a display
row after inserting section headings, and Agenda stores the focused row.
The renderer receives neither the Vault nor the input `State` or `Keymap`.
It still owns widget layout and some display formatting. The model is private
to the TUI.

## Task and Project panes

Tasks and Projects each keep a query, focused pane, stable UUID selections,
and scroll offsets. The asynchronous WorkItem Query supplies all three
primary panes. List preserves grouping, Tree arranges matched rows by Project
and parent, and Board presents rows by persisted status. Project metadata
comes from Outline. Both workspace requests use the existing Saved Views
and Query AST. While a replacement query is pending, pane navigation and
the palette remain available. The loader discards superseded replies.

At wide sizes, Tree sits next to List and Board, with Inspector available as
a third column. Medium sizes show two panes. At 28×6 only the focused pane
appears, and Board shows one status column at a time. Inspector closes back
to its source. A resize adjusts the visible scroll range while preserving
the pane's stored scroll offset and selected UUID.

All property and status writes carry the selected UUID and revision. Undo
binds a stored inverse operation to the revision returned by the forward
write, requires confirmation, and uses the same persistence APIs. Proposal
and Workflow approvals retain their own confirmations.

The `:` prompt parses text into a typed terminal command. View, timer,
settings, and proposal menus invoke the same commands as the prompt.
The edit key and `:edit` share the editor action. A connected session resolves
the selected UUID through the Daemon before opening the local editor. A local
Vault session resolves the source from its own snapshot. The default Linux
session starts with a service projection cache. Explicit external Vault and
non-Linux sessions start with a validated local snapshot.
Manual reload, changes reported by the Daemon, and service reconnection
invalidate the projection cache in connected sessions. The TUI polls the
change marker in the background. Focus is restored from the document or
occurrence identity. Explicit local sessions watch their own Markdown
files and reload the local snapshot.
The session dispatches the resulting action through the existing client or
local path. Text entry, resizing, and service responses follow their own
paths. The daemon receives typed business requests with explicit arguments.
Proposal confirmation also belongs to the terminal layer. The TUI and CLI
display the exact record before passing it to the queue for a locked recheck.

The Month model supplies the month title, grid labels, detail lines, compact
date labels, focused list row, top date bar, month scope summary, and grouped
selected-day agenda. A busy day keeps its `*` marker in both layouts, while the
wide calendar layout distinguishes today (`[dd]`), the selected day (`>`), and
scheduled days (`*`, `!`, `.`) — including when all three coincide (`>[dd*]`) —
using text symbols and modifiers so they remain legible under `NO_COLOR`. The
tall grid also displays `!` for a deadline and `T`/`Today` on the current day.
On wide terminals (100×30 and 110×52), Month displays a top date bar (selected
date, `t`/`:today`, and Day/Week/Month switcher preserving the selected date),
the Month grid, and the selected-day Agenda separated into Timed, All-day,
Tasks & Due, and Ongoing sections (with an optional Scope rail at ≥108 columns).
At narrow sizes such as 28×6, Month reuses the single-pane compact date list and
drills down into Agenda and on-demand Item Detail. The shared Command Registry
registers `calendar.open` (`Enter`, `:calendar open`) and `calendar.pane`
(`Tab` or `Shift+Tab`, `:calendar pane`). The latter switches between Month
and its Agenda. Detail shows title, date, occurrence span, kind, and stable
UUID. The Month return target retains the focused occurrence on the same
date so reentering Agenda restores it. Overlays
(`Space`, `:`, `?`) consume `Esc` before Detail, Detail closes before date-range
selection or view back-navigation, and terminal resizes between wide and narrow
sizes preserve the date, item identity, selection, scroll position, and return
stack. The renderer selects the layout based on terminal size.

The Week model supplies the grid labels, compact day counts, selected cell,
and focused occurrence preview. In the compact layout the panel title shows
the selected hour. The occurrence title gets a line below the day counts
when space permits. When only one list row fits, it appears next to the
selected date. The renderer chooses the layout and the visible range of hour
rows. Enter opens the same occurrence in Day view. Drilling into Day or Agenda
with Enter records the origin view, selected date, and focus so Esc returns
step by step (`Agenda` → `Day` → `Week`, or `Agenda` → `Month`) after clearing
any active date-range selection first. Drilled-down Day and Agenda footers
surface `Esc <View>` (or `Esc clear` while a date range is selected), and
manual view switches clear the return stack.

Calendar views use the same bounded occurrence query. A multi-day recurring
event that starts before the visible range keeps its original span and document
identity. Month includes it in the day markers. Projection errors show their
cause before the source path so the reason fits in a short terminal. Date and
view navigation remain available.

`WorkflowScreenModel` prepares run labels, selected-run details in the
configured time zone, trace titles and viewport data, and contextual
footer actions. The footer only offers `Enter trace` when the selected run
has recorded steps. Trace wraps long lines by default and supports Page Up,
Page Down, Home and End. Press `w` to toggle wrapping and `H` or `L` to pan
the unwrapped text. Left and Right continue to switch steps. The approval
dialog projects its captured run and node,
escaped review text, and configured scrolling keys. Press `y` to submit or
Esc to cancel. If `y` is already bound to another action, the dialog displays
`Enter` for submission and preserves the configured binding. Both submission
keys require a fresh press.

`ProposalScreenModel` prepares list labels, detail titles and viewport data,
empty and unavailable messages, and contextual footer actions. Proposal
details wrap by default. Use `j`/`k`, arrows, Page Up or Page Down, and Home
or End to move through the wrapped preview. Press `w` to toggle unwrapped
inspection. Right or `l` also switches to unwrapped inspection and pans right.
The unwrapped view opens on the first visible source line. Left or `h` pans
back. Compact pending reviews keep approve, reject, and
return visible. Read-only reviews show navigation, and an empty list shows
refresh and return.

Open proposals with `:proposals`, `:proposal`, or `Space a`. Inside the list,
`:proposal refresh` and `:proposal review` use the same actions as `r` and
Enter. The command prompt keeps the current list or detail visible. Esc
returns to the same selection or preview. To refresh or open a different
proposal from a detail, return to the list first. Use `a` or `x` in an eligible
detail to act on the proposal. `:proposal approve` and `:proposal reject`
use those same detail actions. Proposal review actions, global navigation/app
commands, view switches, Space/Views/Create/Time menus, creation forms, timer
controls, and Outline native WorkItem actions (`work.complete`, `work.reopen`,
`work.cancel`, `work.evidence`) share stable `CommandId` descriptors in the TUI
command registry. Shortcuts, Space menus, `F4` Context actions, the toggleable
`F5` Command Palette (`palette = true|false` in `keymap.toml`), and command-line
aliases evaluate the same in-memory context and pass resolved arguments to the
existing TUI actions. Footer hints and dynamic Help use the same eligibility
and effective key bindings, fitting by Unicode display width.

In the proposal panel or on an eligible Outline WorkItem, `F4` lists the
context actions available for the current selection or detail. `F5` opens the
Command Palette (unless disabled by `palette = false`), allowing keyboard
filtering across stable IDs, titles, descriptions, and aliases with right-aligned
query display on narrow screens (such as 28×6). Use arrows (or `j`/`k` in
context menus) to choose, a fresh Enter to run, and Esc to return. A proposal
list review binds the selected UUID; a proposal decision binds the displayed
snapshot; a WorkItem command binds the focused UUID and revision. If the
selection, snapshot, or Vault changes while the menu or palette is open,
activation is rejected with zero writes and asks you to reopen the menu.

Approval shows the record from the detail again
and asks you to type `apply`. The queue checks that same record under its
writer lock for both decisions. If it changed after you opened the detail,
including while you were typing the confirmation, the TUI returns to the list
and asks you to press Enter to review it again. A decision command is ignored
when no eligible detail is displayed.

`GraphScreenModel` projects visible list rows, selected nodes,
adjacent dependencies and dependency edit previews. The TUI shares cached
nodes until a validated Vault snapshot replaces them. When the body is too
short for dependency headings, the list uses the full terminal width.
Graph dependency and Workflow reviews share a scrollable viewport with
grapheme-aware wrapping.
In Graph, `:graph add-dependency` and `:graph remove-dependency` share the
preview actions bound to `a` and `d`. They use the marked source WorkUnits and
the focused target.
In Graph review, use arrows or `j` and `k`, Page Up or Page Down, or Home and
End to read the preview. Enter or `y` applies the
edit and Esc or `n` closes the review.

In the Workflow runs list, `:workflow refresh`, `:workflow older`, and
`:workflow trace` share the actions for `r`, `n`, and Enter.
`:workflow approve` and `:workflow reject` load the selected run for review
like `a` and `d`. The confirmation key shown in the review submits the decision.
In a trace, `:workflow step previous`, `:workflow step next`, and
`:workflow step refresh` use the same actions as Left, Right, and `r`.

Workflow pages, trace steps, and approval previews load in the background.
The terminal keeps the run list or current trace visible while reading.
Esc dismisses a pending detail read. Moving to another run or leaving
Workflow also discards the pending detail, even if you return before the
reply arrives. Approval still requires the confirmation key after the review
has loaded. Once confirmed, the decision is submitted in the background.
You can navigate or close the terminal while it is pending. If the result
is uncertain, inspect the displayed run UUID before retrying.

`TimelineScreenModel` projects the two-week date labels, occurrence markers,
selected row and compact list labels. The renderer switches to the scrollable
list below 51 content columns or five content rows. Both layouts keep the
same date range, selection and navigation keys.

`OutlineScreenModel` projects hierarchy, focus and blocked state. Project
headings use the title style. The `!` marker precedes blocked WorkUnit titles
and the border carries a short legend. Both remain visible in monochrome.
WorkItem descendants use depth-based indentation and a depth label for deeper
rows. The global picker accepts exact UUIDs and focuses the matching Outline row.

`InboxScreenModel` puts the entry title first and styles the local capture
time and tags as secondary metadata. The project picker shows Escape first
in its footer and skips the assignment hint when no project is available.

Shortcut text is projected through the same `Keymap` and modal binding tables
used to resolve input. The main footer, Space action menu, view selector,
creation menu, timer footer, dynamic help overlay, `F4` context menu, `F5`
Command Palette, and Workflow footer reflect user-configured keys in the active
mode (`Normal` or `Select`) and context. Multi-key sequences (1–8
whitespace-separated strokes) display live prefix continuations in the feedback
row, cancel cleanly on `Esc`, and report `Unbound sequence ...` on a miss
without leaking to fallback handlers. `Insert` (forms) and `Command` (`:`
prompt), as well as pickers and confirmation dialogs, retain local input
ownership; `[keys.insert]` and `[keys.command]` tables are rejected with an
explicit diagnostic. The main footer chooses a complete group using displayed
column width, including wide characters in configured keys. `Space` opens the
scrollable action menu. Home and End jump to its first and last entries, and Esc
returns to the current view. Direct keys work at each scroll position.
The selector opens from the main menu with `u` (or its remapped `menu.views`
key). It shows each view on its own scrollable row, marks the current view, and
keeps `Esc back` in the footer. Press a displayed shortcut to switch directly.
Escape returns to the main menu.

The action menu opens Settings with Enter. The command prompt also accepts
`:settings`. General contains timezone and home view. Appearance contains
theme. On Linux, Daemon contains the Worker slot count. Tab and Shift+Tab
move through a single focus order across these
groups. Short terminals prioritize the focused field over the headings.
The form's field order drives navigation and the selected renderer row.
`SettingsScreenModel` projects the preferences form. The form keeps the
timezone as text and validates it when building `AppConfig` on save. Invalid
input remains visible and focus returns to the timezone field. Each visit
reads the current `config.toml` and parses it once to initialize the draft.
The platform applies shared defaults to omitted fields and compares the
captured text when saving. If disk changes while Settings is open, F5 reads
the latest file into the current page and preserves the focused field. This
replaces that page's unsaved draft after a successful read. The full-width
preferences footer shows F5 alongside the other page actions. An
unchanged draft preserves the file or its absence. The header shows when the
focused setting takes effect and how to edit it. The renderer applies the saved theme
immediately. Nonempty `NO_COLOR` keeps the session monochrome and the header
shows that `NO_COLOR` is active. Saving still updates the theme preference
in `config.toml`.
The Worker slot count is limited to 1–4. Saving a change prompts the user
to restart the Daemon. Its startup flag `--worker-slots` overrides the saved
value.
The running Vault keeps its session timezone until restart. The save message
compares the saved preference with that active timezone, so it continues to
show the restart hint after later edits until the two values agree. When
launched with `--timezone`, Settings shows the override on the timezone field
and asks the user to restart without that flag if the saved value differs. Saving
`restore_last_view` also enables recording the current view at the next normal
exit. Esc discards the draft and returns to the action menu.
The startup policy reads `last-view` only when restoring. Startup falls back
to Month for a missing or unrecognized value. A read error opens Month with
a notice and leaves Settings available. Normal exit attempts to record the
view if restore is enabled and reports any write error after restoring the
terminal. The identifiers in `last-view` and the arguments to `:view` share
the main navigation names.

If a readable `config.toml` is invalid at startup, the TUI opens Settings
before loading the Vault. Both entry points share the form's input and save
logic. The startup form starts with defaults and offers `Enter replace` and
`Esc exit`. The Vault opens after a successful
save using the repaired timezone or the explicit `--timezone` override.
If the file becomes invalid during a session, reopening Settings offers the
same replacement. In either case Escape preserves the original file and the
publisher detects edits made after the form opened. File read errors still
prevent repair. F5 also reloads the startup form when the file has been
edited externally. Enter continues with the new values.

F2 opens Keyboard from Settings and keeps the preferences draft in place.
Inside Keyboard, F2 switches between Normal and Select, Left and Right change
scope, and Up, Down or Tab select a command from the registry. Select applies
only to Month, Week, Day, Agenda, Graph and their Space, Views, Create and Time
menus. Navigation skips unreachable scopes. Switching mode from a scope that
has no Select page returns to the main bindings. The compiler rejects explicit
unreachable tables and checks inherited keys only in reachable scopes.
Type a character
to rebind it, or press F6 and enter a sequence such as `z w`. Enter accepts a
sequence into the draft. Esc cancels sequence entry. Delete removes the
selected override and F7 toggles the Command Palette. The editor displays
the effective key for each command, including inherited keys.

Keyboard saves only explicit overrides in `[keys.normal]`, `[keys.select]`
and their context tables, along with a disabled `palette` setting. The same
resolver validates files and drafts, replaces keys and commands overridden by
a more specific layer, and builds the maps used by input and hints. Ctrl+C
always exits. Workflow decisions require a fresh Enter press when `y` is
assigned as a shortcut or prefix in Workflow.

Enter saves and applies the draft. Esc leaves the file alone. F5 rereads the
keyboard file and applies valid bindings independently of preferences.
The SDK snapshot preserves the source text on an unchanged save and detects
external edits. A read error blocks saving until a successful retry.
Invalid files, including flat `[keys]` bindings, show a diagnostic and start
with default keys. Keyboard offers explicit replacement of a readable invalid
file. See [the configuration guide](settings.md#自定义键位) for conversion.

Preferences, shortcuts, Agent routing, and Codex parameters use the same
platform config writer. The writer compares the original file text, including
comment-only external edits.

F3 opens Agents and shows routes and grant counts from `agents.toml`. In a
policy with multiple providers, the selected row previews how many grants
would follow a new default. Enter saves that default. F5 reloads the policy
and focuses its default. On Linux, F6 edits the selected provider's endpoint
path. Enter saves, Escape discards the path draft, and F5 reloads the same
provider. A failed reload leaves the draft on screen. F4 opens the
`codex.toml` editor,
where Tab or arrow keys move between fields and Delete clears the focused
field. Enter saves and returns to Agents. An unreadable file offers F5 retry.
A readable invalid file can be replaced explicitly. Escape discards the draft
and returns to Agents. The preferences draft and focus are retained across
both pages. `doctor --json` supplies the optional installation diagnosis.

The timer menu puts Escape first. At 24 columns the calendar footer also
shows the time-block shortcut and all four timer keys. Other views show the
timer keys available there. Wider layouts show the action names.

The creation menu projects its available actions and displays a `CREATE`
mode badge. Arrow keys scroll through the shared viewport when space is
limited. Home and End reach the first and last entries. Action letters
open their forms from any scroll position, and Escape returns to the
previous menu.

Use the [dependency inspector](tui-daily.md) to follow the selected WorkUnit
from a calendar, outline or graph. The selected edge is an ID. Changing
columns or shrinking the terminal must preserve navigation history.

## Visual hierarchy

- A presentation model supplies the header's view, date context, time zone
  and interaction mode. Short terminals use a single-line header. Narrow
  terminals reserve the mode badge for active operations.
- The body uses bordered panels and distinguishes the focused item from the
  selection range. Month switches to a scrollable date list when its grid
  cannot fit. If a panel has no interior space, keep its list, empty message
  or error text visible without a border.
- The feedback row preserves the latest operation or Vault error. After an
  invalid external edit the TUI keeps the previously validated snapshot.
  When vertical space runs out, the main layout drops its header and then
  operation feedback to keep a content row and shortcut footer alongside the
  Vault warning. At two rows with a Vault warning, content and the warning
  take both rows.
- Main-view footers offer shorter action groups in narrow terminals. Day,
  Agenda and Outline retain a visible Graph shortcut. `?` opens the full
  help overlay. Modal prompts show their own confirmation and dismissal keys.
- The creation form projects field labels, default values, focus, and the
  Enter action into `CreationScreenModel`. Each field occupies one row.
  Short terminals keep the focused row visible and narrow terminals retain
  the end of the active input, the cursor, and the primary actions.
  The Create menu and `:create` subcommands open the same forms. Project and
  all-day event forms default to the inclusive date selection. The deadline
  form defaults to the focused day. Task capture uses the selected Project
  and its observed revision.
- WorkItem capture uses the selected Outline Project or WorkItem and its
  observed revision. A form displays its destination and preserves the draft
  on a revision conflict. Other views default to an independent root, and
  `:create work-item root` opens that form from Outline. Successful creation
  refreshes Outline and focuses the saved UUID.
- Outline shows native estimates and planned intervals. `:work-item estimate`
  and `:work-item plan` submit explicit set or clear operations with the
  selected row's revision. `:work-item evidence` opens a scrollable view of
  the recorded Workflow Binding and run/step references for the selected row.
  Escape returns to the same Outline selection.
- The deadline and time-block forms project their labels and actions. Both
  time-block menus and `:time-block` open the WorkUnit picker on the current
  date. On Linux in the default Vault, it uses the Daemon Outline projection.
  The picker and editor share the rows captured at open, so a background
  refresh cannot change the revision the user submits. Short
  layouts prioritize the active field, and the time-block picker reserves
  space for the selected WorkUnit. Narrow footers keep Enter and Esc visible.
- The Create menu and `:reminder` use the same reminder form. In a connected
  session, the Daemon Outline identifies the selected Task or WorkUnit for
  reminders and the selected WorkUnit for timers. A query error is displayed
  before either command proceeds.
- `:saved-view` opens a WorkItem query picker with the five built-ins and any
  custom IDs. The list keeps the selected entry visible on short terminals.
  Enter opens the selected definition in the WorkItem query panel, which
  displays flat rows or single-level groups. The command prompt creates
  definitions, saves the active query, and updates or removes an open custom
  definition. Errors appear in the status line. On a config conflict, the
  open query remains available and reopening the ID picks up the new
  definition. Saved Views persist separately from navigation state.
  [Commands and configuration](workitem-query.md#saved-views)
- `/` from a WorkItem query opens the command prompt for `:work-search`.
  Enter opens the selected row's property editor with its observed UUID,
  revision, and values. The editor shows one field at a time, including
  at 28×6. Tab changes the active field and Enter saves the patch. On
  conflict the editor retains the draft and the query refreshes behind it.
  [Search and editing contract](workitem-query.md#文字搜索)
- In a WorkItem query workspace, `Space` toggles `[x]` marks on up to 16 rows
  across filter switches, capturing each row's observed revision and page digest
  without silently replacing it on filter switches or reloads. When marked rows
  are hidden by the active filter, the panel title and feedback show the total
  and hidden mark counts (`N marked (M hidden)`) alongside explicit `c` and
  `:work-batch clear` clearing controls. `:work-batch` opens a scrollable review
  modal showing each target UUID, title, field/status/parent/Project change,
  affected descendant count, and displayed/current/proposed revisions.
  Confirmable previews display `Enter confirm  Esc cancel`; Escape cancels
  without writing and preserves the marks, while Enter submits the bound
  approval, clears marks on success, reloads the query, and displays the
  per-UUID receipt or conflict review. In-memory 28×6 monochrome tests verify
  single-page and cross-filter marking, hidden-mark counts and clearing,
  preview footer layout, cancellation with zero writes, and confirmation.
  [Batch and move contract](workitem-query.md#批量操作结构移动与恢复)

`theme.rs` defines background, surface, active surface, border, focus border,
primary, secondary and muted text, accent, success, warning, error, selection,
and disabled tokens. The saved `tui_theme` selects the default, high-contrast,
or monochrome palette. A nonempty `NO_COLOR` selects monochrome, which retains
bold, reverse video, and selection symbols.

## Verification

Run `cargo +stable test --locked -p mcbtodo-tui` for the terminal tests
and `cargo +stable xtask smoke tui` on Linux for the pseudo-terminal
journeys. Keep the assertions close to the action that could change
a user's data.

- [The delivery test](../crates/tui/src/tui/desk/attachments/delivery.rs)
  counts calls to a temporary program through the real window worker.
  It checks preflight cancellation, changed revisions, missing replies
  and recall followed by a recipient switch. [The execution test](../crates/tui/src/tui/desk/items/tasks/tests.rs)
  also reads the running timer after a rejected draft or a disconnect.
- [The connection test](../crates/tui/src/tui/desk/connections/tests.rs)
  opens Desktop and terminal sessions as the same local owner. Desktop
  can review a project. The terminal must reject both a fresh review
  and the choice passed from Desktop. The separate interactive terminal
  still requires the owner's confirmation.
- [The terminal journeys](../xtask/src/journeys/tui.rs) run an account
  with read and draft rights. A reply containing `/done` stays text,
  a proposal remains a draft and the owner checks the acting identity.
  Another journey selects one of two edits, changes its interval,
  confirms it and undoes it. CLI reads check both items at each decision.

The SQLite PTY journey starts with two CLI-created intervals on different
days, moves and undoes the second, rejects an overlap, appends and removes
an adjacent interval, then submits an entire shift through a shared plan.
CLI reads check the work identity, unchanged siblings and due date at
the boundaries between preview, submission and application.

The in-memory `TestBackend` tests check rendered cell positions and modifiers.
They cover mixed Chinese and Latin text, a long title clipped inside narrow
borders, cursor focus in monochrome, help and Vault error placement at low
height, visible date selection in the compact Month layout, and a five-row
Agenda with mixed Chinese and English text and a complete shortcut group. A
24×5 monochrome Agenda test preserves the focused entry and both status messages
when the list fits only without its panel. A second test at 24 columns verifies
that the selected mixed-language entry stays visible at heights of four, three,
and two rows while the surrounding rows adapt. A 96-column in-memory Graph test checks
the complete mixed-language title at five rows and dependency details at twelve.
The Workflow list distinguishes empty and unavailable states at 24×5
with concurrent feedback and a Vault warning.
Existing calendar and input tests cover navigation, selection, keymap overrides and
the compact Day footer. Week coverage checks compact counts and grid
alignment. An in-memory fixture verifies that the same mixed-language
overnight occurrence yields the original start, continuation marker and
focused preview. Creation-form fixtures check the selected date, feedback,
and save actions in 28×6 monochrome, plus a clipped Chinese and English
title and a visible cursor in high contrast. A 30×6 high-contrast Workflow
fixture asserts mixed-language cell alignment, focus, the right border, and
footer changes for waiting, unknown, and empty states. A wide-screen
assertion checks that a run with zero steps offers no trace shortcut.
The 24×5 monochrome Workflow approval fixture checks the panel boundary,
remapped scrolling, confirmation and Escape. A separate fixture checks the
`Enter` fallback when `y` is configured for movement.
Timeline fixtures verify the start `>>` and continuation `==` markers for an
overnight occurrence and preserve the document focus when moving dates. The
30×6 monochrome buffer test checks Chinese column alignment, long-title
clipping, selection, the right border and the footer.
`shortcut_hints_follow_the_same_keymap_as_input` verifies that configured
movement, menu, help, reload, quit, picker, and view keys appear in the
corresponding footer, menu, help, and Workflow states.
The Month footer test uses Chinese key labels at 25, 30 and 80 columns and
checks that the selected hint fits. The 24×5 menu test checks the mode, right
border, footer, Home and End, and direct access to proposals from the end.
The 28×6 in-memory proposal fixture checks mixed Chinese and English content
and exact footer text for empty, pending, and read-only states.
The 24×5 detail fixture checks mixed-language wrapping between panel borders,
access to the last content row, return to the start, horizontal panning,
and approval after navigation.
The shared Proposal and Workflow trace viewport anchors the first visible
grapheme in the wrapped text across terminal resizes. Explicit navigation
sets a new anchor. Returning to wrapped mode follows vertical movement made
while unwrapped. Proposal fixtures verify a mixed-language source line at
24×5 and 70×5, and a long line through repeated resizes from 24×5 through
28×5, 88×5 and 24×12. End establishes a new anchor at the last source line.
The 24×5 trace fixture checks the step label, the continuation row between
both borders, the final row, horizontal panning, the next-step request
and Escape back to the run list.
Graph tests verify the selection shortcuts in 30×6, and verify that the
edge and blocking-state preview can be read in 28×6 before applying or
cancelling a dependency edit.
Help shares the review viewport. In 28×6, the End key reaches the last
shortcut, Home returns to the start, and closing help restores the view.
The 28×5 modal cases verify deadline input and actions, a matching Chinese
WorkUnit in the time-block picker, the focused end time and cursor, and the
complete confirmation and Esc actions.
Outline fixtures cover a 23×5 monochrome terminal, the focused WorkUnit marker,
wide-character alignment and source identity. The in-memory high-contrast
fixture also checks project headings, indentation and the empty state.
The 24×5 Inbox fixtures check the selected mixed-language title and right
border, focus and source identity, Escape and Enter in the project picker,
and the available actions when either list is empty.
The 24×5 timer menu fixture checks Escape and the available actions for
calendar and non-calendar views. It also verifies that the calendar row and
right border remain visible under the menu.
The 24×5 creation menu fixture checks that Home and End bring the first
and last actions into view inside the border. It exercises returning with
Escape and opening the time-block picker by its existing shortcut.
The 24×5 monochrome view selector fixture checks the mode badge, current
view label, panel border, and Escape footer. It scrolls through all nine
view shortcuts, then checks Home, End, return to the main menu, and direct
entry into Workflow.
`cargo xtask smoke` exercises the real TUI under a pseudoterminal. Its
development-only `vt100` parser reconstructs the current screen across
incremental cursor updates. The startup fixture uses an isolated workspace
and an empty `PATH`. A second process uses a 28×6 pseudoterminal and
`NO_COLOR=1`. It opens Help from the compact Month view, sends the terminal
sequences for End and Home, checks the corresponding text on screen, and
returns to the selected date. It then checks the first and last actions in
the menu and returns to the selected date before quitting.

Visual fixtures for every modal and complete extraction of view formatting
remain part of Phase 4. See the [architecture assessment](architecture-assessment.md).
