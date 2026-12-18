# TUI Design and Verification Workflow

For [shared plans](../../docs/day-plans.md), run `bash crates/tui/smoke-daily.sh --workbench`. Check narrow review, external changes and switching between work and a specific time block. Compare the desktop sequence in `bash gui/smoke-x11.sh --plan`.

For [next-day work](../../docs/resume.md), replay
`bash crates/tui/smoke-daily.sh --resume`. For date tracking, compare live
and fixed days using `bash scripts/smoke-midnight.sh` with both clients on PATH.

Use this workflow when changing TUI rendering, screen state, keymaps, layout,
theme, status messages, dialogs, or terminal compatibility. Preserve current
business and interaction semantics while separating presentation from data and
behavior.

## Presentation Boundary

The terminal session owns input polling, action dispatch, and terminal handoff.
Collect the active view's rows and form context in `screen_data` before building
`ScreenModel`. Project the model from the collected data and in-memory input
state. A Ratatui renderer receives that model, theme, and metrics and draws it.
Use in-memory rows to test the projection and the session's load-and-present
path to test integration.

When the command prompt and a shortcut or menu expose the same operation,
dispatch a shared typed command and test both entry points. Resolve the
active selection into explicit IDs before invoking a business operation.
Keep the terminal input and the Daemon request independent.
For Tasks and Projects, verify distinct List, Tree and Board selections and
Inspector return by UUID. Repeat at 28×6, including resizing while a scrolled
row is selected. Use a delayed WorkItem query to exercise palette and pane
navigation. For property edits and confirmed Undo, compare record bytes after
an external revision change and check the visible failure feedback.
For `:create` and the Create menu, exercise form submission to verify that
both inputs carry the same selected dates or Project identity and revision.

For WorkItem planning and Evidence, exercise the selected Outline row through
the command prompt in both explicit Vault and default-daemon PTYs. Check the
estimate display, set and clear one plan, open and dismiss the Evidence panel,
then confirm the same UUID and the updated fields from a fresh CLI process.

Exercise `:work-item history` after capture, plan, complete, reopen, and
complete again. Confirm both completions and the intervening reopen in order
and with the Vault timezone offset. Repeat after restarting the terminal and
the default Daemon, including a narrow `NO_COLOR` terminal.

Keep domain identity and occurrence identity distinct. A repeated calendar row
must retain the selected object and occurrence date/time. Shared screen data may
serve the desktop inspector or future web clients, while terminal coordinates and Ratatui styles
remain presentation details.

For a form backed by the daemon or an explicit local Vault, open it with
already-loaded context and the observed revision. The key handler edits the
draft and emits typed actions. The terminal loop executes open, refresh, and
submit actions against the selected source. Use `daemon_client` for workspace
IPC write outcomes. Verify that a stale deadline preserves the draft, requires
an explicit `r` refresh before another submission, and never changes the
selected source on connection failure.

## Design System

Centralize theme tokens for background, surface, active surface, border, focus
border, primary text, secondary text, muted text, accent, success, warning,
error, selection, and disabled state. Centralize layout metrics and reusable
components. Do not duplicate colors, border rules, or spacing in each renderer.

Render the current title and context first, then mode and focus, content hierarchy
and whitespace, dialogs, empty/loading/error states, footer hints, narrow layouts,
Unicode width behavior, no-color output, and high-contrast output. Footer hints
show only the current context's three to five most relevant actions. Full help
belongs in the help overlay or command palette. Key labels must be projected from
the same `Keymap` used for input whenever remapping is supported.
Give the help overlay a scrollable viewport. Test reaching the last shortcut
in a short terminal and returning to the same view and focus.

Fit main-view shortcut groups by terminal columns, including wide characters
in remapped key labels. Select a complete shorter group when space is limited.
Use the shared menu viewport for the main action, view and creation menus.
Check that Home, End and Esc work in a 24×5 monochrome buffer and that direct
action keys work from any scroll position. Include menu navigation in the
28×6 pseudoterminal smoke.

Keep one preferences form in input state and project it through
`SettingsScreenModel`. Build `AppConfig` at save time. Derive General,
Appearance, and Linux Daemon headings from the field order and available height. Keep input
and rendering on that same field order. Test that
reverse focus crosses groups and that the headings appear in order at 64×14.
Keep only the timezone's
editable text as transient input state. On a failed save from another
field, focus the timezone and keep the entered text. Keep
configuration reads and writes in the platform layer. Use
`AppConfig::default()` for omitted preferences, with the same defaults in the
TUI and other entry points. Test empty and partial files, invalid values, and
unrecognized keys separately. Verify that an invalid timezone and Esc leave
the saved configuration untouched. Verify that a save rejects intervening
changes, including comment-only edits, and reopening Settings reads the new
values. An unchanged draft preserves file bytes or absence. If a manual edit
breaks a readable config during a running session, check the explicit replace
action at 24×5, cancellation, a subsequent conflict, and a successful repair.
At 24×5, check the focused value,
validation error, and save and cancel hints. Verify that focus follows the
theme row at the same size. Start the PTY smoke with a partial config and
`--timezone`. Verify the defaults, the focused field's apply timing, and the
timezone override notice. Save the preferences, including Worker slots on
Linux. Check the restart hints and restart the TUI without `--timezone`. Compare the bytes of
`agents.toml`, `codex.toml`, and `keymap.toml` before and after the save.
Exercise successive saves while the session still uses the old timezone.
The restart hint persists after saving another field or an unchanged draft,
and clears when the saved timezone matches the active Vault.
Use one view-name mapping for the `:view` command and `last-view`. Verify
that the Month startup policy skips the state file and that restore falls
back to Month for an absent or unrecognized saved value. With an unreadable
saved view, verify that Month opens with a notice, quit succeeds, and Settings
can disable restoration. Record the view on normal exit.
Check the palette on the rendered screen before restarting to verify that a
successful save applies the theme in the current session. Exercise startup
with the obsolete `MCBTODO_TUI_THEME` set to an invalid value. Restart with
`NO_COLOR` and verify its hint, a changed preference on disk, and the
monochrome palette after saving.

Open Keyboard with F2. Use the same action table for defaults, edit rows,
validation scopes, and input normalization. Keep the preferences draft while
editing shortcuts. Use the platform `ConfigSnapshot` for both settings pages.
It owns change detection and uses the same file comparison and publication
path for both files. Verify that an unchanged keymap save keeps an absent file
absent and preserves comments in an existing file. Test saving and discarding
`keymap.toml`, a duplicate binding, a concurrent edit, and the focused row in
a 24×5 buffer. Exercise the production configuration reader for malformed
bindings and symlinks. Round-trip a single Unicode character through the
same snapshot used by Keyboard. Verify
the saved key in both input and Help, and check that Ctrl+C still exits
when bare `c` is remapped. In the PTY smoke, save a binding, use it in the
same session and after restart, and compare the other config files with
their pre-save bytes.
Start the TUI with an invalid optional keymap and verify that the startup
notice and default input are usable. Check that Keyboard advertises replacing
the invalid file, Escape preserves it, and an intervening edit still blocks
publication. Exercise the repair and subsequent restart in the PTY smoke.

Open Agents with F3. Project the shared `doctor` discovery result without
performing I/O in the renderer. Use PTY smoke to open Agents with a
modified preferences draft, return with Escape, and save the original draft.
With multiple configured providers, verify the selection previews the inherited
grant count and Enter saves that provider as the default. Exercise the changed
route and unchanged explicit grants through the policy reader.
Use F6 to edit the selected provider endpoint. Cover cancellation, invalid paths,
and comment-only conflicts. Exercise the route with the saved policy reader
and check the other provider and exact revision grants.

Use the same rule for the proposal queue. Project unavailable, empty, list and
detail states before rendering. Keep eligible decisions and return visible in
compact and normal detail footers. Pending details offer both decisions.
An Applying workflow publication offers approval with confirmation. Other
Applying and terminal details are read-only.
Exercise `:proposal refresh` and `:proposal review` through the command
prompt and compare them with `r` and Enter. Exercise `:proposal approve` and
`:proposal reject` from a displayed pending detail and compare them with `a`
and `x`. Route proposal commands (`proposal.open`, `proposal.refresh`,
`proposal.review`, `proposal.approve`, `proposal.reject`), common navigation/app
actions, views, menus, creation entries, timer controls, and Outline native
WorkItem lifecycle/Evidence commands (`work.complete`, `work.reopen`,
`work.cancel`, `work.evidence`) through the TUI command registry. Use the shared
eligibility rules and modal keymap bindings for shortcuts, multi-key sequences,
Space menus, command-line aliases, footer hints, dynamic Help, the `F4` context
menu, and the toggleable `F5` Command Palette (`palette = true|false`). Keep
forms, pickers, confirmations, and the command prompt owning their local input
state, and reject `[keys.insert]`/`[keys.command]` plus prefix, duplicate, and
reserved-key conflicts with exact diagnostics while keeping legacy `[keys]`
files readable and editable. Context menus and the Command Palette own input
until Esc or a fresh Enter, and revalidate the captured anchor (context, view,
source, proposal UUID/snapshot, or WorkItem UUID/revision) on activation.
At 24×5, keep the selected proposal and command input visible
together. Verify that Esc restores the same preview, a list command issued
from a detail does not act on the row behind it, and a held Enter does not
repeat a decision.
In the PTY smoke, corrupt an unrelated record after opening a populated list.
Check that the unavailable list hides old rows and disables both Enter and
`:proposal review`. Remove the corrupt record, retry, and review the same
UUID at its new row. In compact and normal PTYs, check that neither reject
entry point acts on an Applying workflow snapshot. Confirm approval and
verify the published revision against the reviewed snapshot.
In the PTY smoke, replace the proposal under the same UUID after the detail
opens and, for approval, again as a separate case while confirmation is
waiting. Verify both entry points report a conflict and require a new review
without writing the queue or Vault. Verify that both decisions work after
opening the current record and that approval still requires typing `apply`.
Wrap proposal detail at grapheme boundaries by default. At 24×5, test that
Page Down reaches the continuation of a mixed-language line, End reveals the
last content row, and Home restores the first row. Preserve unwrapped
inspection with `w` and horizontal panning with arrows or `h`/`l`.
Verify both borders and the pending actions at that size.
Resize the wrapped preview from 24×5 to 70×5 and check that the same
source line stays visible. Move to a different source line in unwrapped
mode, switch back to wrapping, and verify that the line remains visible
after narrowing the terminal again.
Within a long wrapped source line, keep the current grapheme in view
across repeated resizes, including a width that removes wrapping and a
height that displays the entire preview. Verify that End sets a new anchor.
Use the same viewport for Workflow trace. In 24×5, verify the step label,
wrapped output, the final row, horizontal panning and Escape. Preserve
Left and Right for adjacent step requests and `H` and `L` for panning.

Exercise a held Daemon reply for a Workflow trace or review. Keep terminal
input responsive and show loading feedback. Esc, selecting another run, and
leaving Workflow discard the old detail reply. Reopening Workflow queues at
most one first-page refresh behind the in-flight read. Verify that the
confirmation key submits only after the review opens, with the token derived
from the displayed run.

Hold a confirmed decision reply while navigating and trying another Workflow
action. Verify that the session sends one decision, accepts replies after
leaving the view, and reports the run UUID when a connection drops before
confirmation. Check that a matching receipt updates the cached run.

Project the Graph list and dependency edit from the installed Vault snapshot.
Refresh the cached nodes when the validated snapshot changes and format only
visible rows. At 96×5, give the Graph list the full width and check that the
focused mixed-language title fits inside the panel. At 96×12, verify that the
same focus shows prerequisite and dependent details.
Graph and Workflow confirmations share the review viewport.
Test scroll, confirmation, cancellation, and access to the complete preview
in a short terminal.
For Workflow approval, check the review snapshot and configured movement
labels in 24×5 monochrome. Use `y` to submit, or `Enter` when `y` is already
assigned in the keymap. Verify that the configured key still moves the preview
and that holding the submission key never counts as a fresh press.
Capture the approval review identifier from the same run summary as the
displayed text. Submit that identifier even if the run list refreshes while
the modal is open. When the Daemon reports a review conflict, require a new
inspection and confirmation.

## Required Test Matrix

The Month projection supplies concise date and marker labels for both the
grid and the compact list, the detailed cell line and the focused list row.
Test simultaneous busy and deadline entries without a Vault. At compact
sizes, check that the same selected date remains visible inside the panel.

Replay Month home at 100×30 and 110×52 against a temporary explicit Vault
and an isolated Linux Daemon. Check the active keymap in the date bar,
day/week/month switches at the same date, and the selected day's grouped
agenda. Check Unicode and date markers in default, high-contrast, and
`NO_COLOR` output. Use `calendar.open` and `calendar.pane` through the
registry. Select the second occurrence, open Detail, resize to 28×6 and
back, then verify the stable occurrence, focused row, and return targets.
Cover overlay dismissal, selection cancellation, the #49 return stack, and
the complete keyboard sequence at 28×6.

Week projects the selected hour and occurrence title. Verify daily counts
and the focused preview at 42×18. At 24×5 in monochrome, keep the preview
beside the selected date, check Chinese alignment and the right border, and
verify that Enter opens the previewed occurrence.

Use the bounded calendar projection for Month, Week, Day, Agenda, and
Timeline. Verify that a multi-day recurring event can retain its original
span and source across a month boundary. When projection exceeds the
per-rule bound, show the reason in a 24×5 buffer and leave navigation
available. Compare snapshot source paths and revisions for watch refresh
so an edit to a recurring template is detected regardless of the active view.
On the default Linux Vault route, accept a Month result only after all
Calendar chunks arrive. Use the [large-Vault acceptance](../../benchmarks/calendar-month/REPORT.md)
to verify complete ordered rows, mixed-client behavior, and Day, Week, and
Month navigation against a real Daemon.
In an isolated Linux PTY, hold a Month response and open Agenda at the
selected date. Verify the exact dated occurrence before and after releasing
the held response. Replay with a held response and confirm `q` exits cleanly
within 250 ms while the relay still holds it. Measure first navigation feedback
and complete data arrival separately. In both connected and standalone modes,
check that Esc restores the date and focused occurrence across a resize to
28×6. Exercise timezone and Vault invalidation, rapid navigation, and retry
after a connection error.

For a timed recurring event during a DST fold, show both offsets when
the local end time precedes the local start time. Check that Day and Agenda
retain the same occurrence through reload and resolve it to the template.

The deadline and time-block forms prioritize the active input and dismissal
action in a 28×5 terminal. Test that the time-block picker keeps a matching
WorkUnit visible, the document picker keeps a Chinese match visible, and the
editor retains the current time and cursor. In a 28×4 monochrome terminal,
verify focus, validation feedback, and the dismissal action together.
Preserve the existing revision capture and Esc transitions.

For deadline editing on Linux, verify the default Vault reads the original
deadline and revision from the Daemon and submits through the same service.
Keep the draft on stale rejection and require `r` before resubmitting. Check
that an unchanged displayed date preserves its timestamp and that connection
loss after submission prompts verification. Verify local editing on an
explicit external Vault separately.

The Outline model projects hierarchy, focus and blocked state. Show the
blocked marker before the WorkUnit title and label it in the border legend.
Verify the marker, focused source, and Chinese cell alignment in a 23×5
monochrome terminal. Use in-memory rows to check indentation, project headings
and empty state in high contrast.

Keep Inbox titles visible before capture times and tags when rows are clipped.
For the Linux default Vault, exercise Inbox and Project rows that are absent
from the client snapshot. Submit the Inbox revision seen when the picker
opened and verify that a stale revision prompts a reload. The systemd smoke
assigns an entry in one TUI and opens the resulting Task in a second TUI.
Use a 24×5 fixture to verify the title, selected source, border, and project
picker controls. Empty Inbox and project lists show only applicable actions.

For the Linux default Vault, open Graph from an Outline WorkUnit that is
absent from the client snapshot. Draw the service rows and follow edges in
both directions using the returned UUIDs. Assemble the full result before
resolving edges between frames. Keep the explicit external Vault path under
the existing local Graph tests.

Keep Escape first in the timer menu. Check in 24×5 that the calendar shows
the block shortcut and timer controls, the non-calendar menu shows the timer
controls, and the calendar row still fits between its borders.

Use the scrollable viewport for the projected creation menu. In 24×5, check
Home and End, the right border, Escape back to the previous menu, and direct
access to the time-block picker with its shortcut.

Give the view selector one row per view in the same viewport. Show the current
view, keep Escape back in the footer, and verify that every shortcut can be
read in 24×5 monochrome. Configured shortcuts must open their view directly
from any scroll position.

Test normal, narrow, and short terminals. Include Chinese, mixed Chinese and
English, wide Unicode characters, long titles, truncation, selection, focus,
dialogs, errors, no-color terminals, and high contrast themes. Assert visible
boundaries, text positions, clipping, overlap, and alignment. A no-panic test is
not sufficient.

When a panel has no interior space, prioritize the list item, empty state
or error text. At 24×5 in monochrome, verify that Agenda keeps the focused
entry and selection mode visible alongside action feedback, shortcuts and
a Vault warning. Verify that Workflow keeps its empty or unavailable message
visible with the same chrome and offers Refresh in both states.
With a warning and operation feedback present, verify the focused Agenda
entry at 24 columns and four, three, and two rows. The main layout drops
its header, then feedback, then the shortcut footer as height decreases.

Keep visual changes separate from storage and IPC migrations. Preserve calendar
occurrence semantics, mode transitions, navigation, approval prompts, and other
existing key behavior unless the change explicitly updates the contract and its
help text.

For Linux default-Vault Task capture and Project, Deadline, all-day event,
one-time reminder, and time block creation, exercise the Daemon path with
`cargo xtask smoke-systemd`. Keep the draft open when the service is absent.
Send the first Outline and Task capture keys as one PTY write. With a delayed
Outline response, check that input remains responsive. Verify that pending
capture uses the restored Project UUID after reordering, displays the Project
from that response, and submits its revision. Dismiss the request on further
input and require a new selection if the original Project disappears.
After an ambiguous response, report the submitted UUID and, for time blocks,
the submitted interval. Require the user to check the Vault before retrying.
Check that stale WorkUnit revisions are rejected and a successful save focuses
the new occurrence. Cover foreground behavior for supported external-Vault
forms. Reminder creation remains limited to the default Vault. Verify its
Inbox entry without requiring desktop notifications.

Read the saved Project dates, all-day event and WorkUnit block back from a
separate CLI process with `calendar --daemon`. Query both days of the
cross-month event and the first day after it. Open a new TUI on the
continuation date and check that Day renders the event through the same
service. With the service stopped, verify that the calendar shows the start
hint and navigation works. Exercise an external Vault in the offline
terminal smoke. Use the same date-window response for drawing and selection.
On refresh, keep the exact selected occurrence if it is still present.

Open a second TUI after capturing a Task and confirm the saved title appears
in Outline. Use the same Outline response for drawing, selection and the
Project revision in the Task form. Keep the draft open on a stale revision.
Verify that a truncated multi-frame response does not publish partial rows.
Check that global search can find a document by title and source path from the
same response and focus it in Outline even when the local snapshot lacks it.
Check the startup hint and Esc dismissal when the service is offline.

For the default daemon, verify [versioned views](../../docs/vault-views.md)
through the real session. Check that the picker and Outline share rows, that
stale asynchronous responses are discarded, and that a failed or partial
reply leaves the last complete version available for retry. Test explicit
reload, date and timezone changes, and manual recovery after a missed event.
For [structural patches](../../docs/vault-plans.md), check insertion, removal,
reparenting, rename, shifted rows and a stale UUID at the old index.
Reapply the retained transition from another client and compare a fresh view.

For WorkItem capture, exercise CLI and TUI in both the explicit external Vault
PTY smoke and the systemd PTY smoke. Cover independent and Project trees,
legacy Task and WorkUnit parents, a leaf at depth six, and focus after saving
or searching for a UUID. Match UUID and revision to the persisted Markdown on
reopen, and compare the original fixture Markdown bytes. Stop the transient
service to check that default CLI creation requires the Daemon. After restart,
check the restored view and captured rows.

For native WorkItem lifecycle, use the selected Outline row and its displayed
revision for `:work-item complete`, `:work-item reopen`, and
`:work-item cancel`. Refresh the row after the write and preserve UUID focus.
Exercise both PTY routes with a dependent item and a fresh CLI UUID lookup.
Check that completion unblocks the dependent, reopening reblocks it, and
cancellation leaves the prerequisite unsatisfied. Test stale and invalid
writes against the same fixture and verify the v1 completion journal.

For `:work-query`, run `cargo xtask smoke-work-query` after building the
CLI and Daemon. Compare ordered UUIDs and group placement in local and
connected PTYs against the same frozen CLI and MCP requests. Check the
28×6 layout, empty results, and explicit errors when the service is absent.
Keep bracketed paste scoped to the command prompt. A rejected oversized input
must never submit its retained prefix. For refreshes, discard responses from
older generations, keep the selected UUID when it remains present, and apply
the minute refresh only to queries that use the live clock.

For native WorkItem dependency editing, create native items in different
Projects through CLI and TUI. Exercise `:work-item add-dependency` and
`:work-item remove-dependency` from Outline on explicit Vault and temporary
default Daemon PTYs. Confirm both blocked and ready rows appear after writes,
that the UUID remains focused, and that a reopened session reads the same
revision as CLI. Check reverse cycles, stale target revisions and invalid
prerequisite UUIDs against the original Markdown files. Cover mixed schema
prerequisites and compare the legacy bytes and completion events.

The same smoke covers `:saved-view`. Save from the query panel, close and
relaunch the TUI under the same home, then reopen by ID and through the
28×6 monochrome picker. Compare the frozen CLI and PTY results for sorting,
groups and missing estimates on both query routes. Verify that a CLI
concurrent update triggers a conflict in the open TUI and that reopening
allows a retry. Exercise invalid config and permissions, a missing ID and a
referenced Project UUID that no longer exists. Compare Vault file and
directory inventories before and after these operations.

The same smoke compares ordered UUIDs for `query --search` and `:work-search`
through both Vault routes and opens a search with `/`. Enter the selected
query row's property form. Verify single-save changes to every native field
and a reopened editor in a monochrome 28×6 PTY. Change that item through the
CLI while keeping the form open and confirm the stale save retains the
draft. Reopen the refreshed row and check the winning value. Exercise a v1
Task edit and an unsupported mixed patch. Stop the Daemon during editing
and confirm the error and retained draft.

The same smoke exercises multi-select batch operations (including cross-filter
selection), structural moves, and recovery through both external and Daemon
routes on copies of the mixed fixture. Mark rows with `Space`, preview
`:work-batch patch`, verify UUIDs and changes with zero writes, cancel with
`Esc`, trigger a concurrent CLI edit to confirm stale rejection in both PTY and
CLI, then retry cleanly after a fresh query while preserving v1 schemas. Also
mark item A under filter A, switch to disjoint filter B, verify visible
hidden-mark counts (`1 marked (1 hidden)` / `2 marked (1 hidden)`) and `c clear`,
preview both UUIDs with their original observed revisions and diffs, confirm an
external edit to hidden item A rejects confirmation with zero writes without
silently updating its revision, clear marks with `c`, then re-mark across A/B
and publish both. Reject cycle, wrong-Project, and archived moves/patches with
zero writes; confirm a subtree move updates descendant inherited Project without
touching descendant files; and verify `:work-batch restore` and CLI undo-cancel
preserve UUID, references, Evidence, and Markdown body byte-exact and remain
visible after reopening a fresh PTY.

For native WorkItem dependency editing, create native items in different
Projects through CLI and TUI. Exercise `:work-item add-dependency` and
`:work-item remove-dependency` from Outline on explicit Vault and temporary
default Daemon PTYs. Confirm both blocked and ready rows appear after writes,
that the UUID remains focused, and that a reopened session reads the same
revision as CLI. Check reverse cycles, stale target revisions and invalid
prerequisite UUIDs against the original Markdown files. Cover mixed schema
prerequisites and compare the legacy bytes and completion events.

## Verification

Exercise [dependency navigation](../../docs/tui-daily.md) with a pending
lookup, narrow terminal and changed blocker. For shared client changes,
check the separate [desktop window](../../docs/gui-daily.md) with the
same Daemon and a private temporary home. Check that returning to the agenda
restores the selected occurrence. Compare auto-refresh after a batch with R.

Run focused TUI tests and the complete workspace checks.

For joint acceptance, use the fixed release candidate and the deterministic
large Vault. Compare key-to-visible feedback, settled data, and projection plus
draw separately. Record the PTY dimensions, backend, sample sizes, and raw
timings. Replay through a relay that holds actual replies to verify that input
stays responsive during reads. See the
[Phase 3 joint acceptance](../../evidence/phase3-joint-acceptance/report.md)
for the commands and the 50 ms input and 16.7 ms render measurements.

```sh
cargo test --locked -p mcbtodo-tui --lib tui::
cargo fmt --all -- --check
git diff --check
cargo xtask check
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
```

When snapshot infrastructure exists, review the rendered snapshots at the
specified terminal sizes. If a terminal capability or font renderer cannot be
verified in the current environment, record the limitation and keep the status
partial.
