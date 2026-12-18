# Daily work in the terminal

Run `mcb init` once, start `mcbtodo-daemon` and open `mcb tui` in the same
account. Press `?` for help, or Space to see actions. Each command below
ends with Enter. Review the item, then press `y` to save or Esc to cancel.
Backspace in a review returns to an editable value where available.

## Arrange a day with an agent

Run `mcb tui --workbench`, type `:workbench`, or press Space then `w`.
The workbench follows today in the workspace timezone. Use `--date 2026-12-19`
to pin a day, or `[` and `]` to change dates. Pending includes overdue,
unscheduled and unfinished work from yesterday. Ready lists work you can
start. A task can appear in both lists. Timeline shows the day's commitments.
The arrow `↔` marks the same work in another column and `!` means blocked.
Use Tab or Shift-Tab between columns, arrows or j/k within a column. Small
terminals stack the columns or show just the active one.

1. Press `p` for shared plans, or open `:plan` directly from the main
   view. Press `r` to see new drafts from another client or an MCP agent.
   Select one and press Enter to inspect each change. Use PgUp/PgDn to
   read long diffs and overlapping appointments. A `!` in the plan
   heading flags conflicts or issues even in a short terminal.
2. Use Space to include or skip a change. Use `e` on a proposed time,
   deadline or title to enter a replacement. For example, `10:00 10:45`
   keeps the proposed date. Prefix it with `YYYY-MM-DD` for a different
   date. Saving an adjustment updates the shared draft immediately.
3. Press `+` to pick more work from the board. Choose `s` to schedule,
   `m` to move a block or `n` to remove it. Moving or removing targets
   the highlighted time block or the previous block in Pending. A new
   time defaults to the board date. Use `d` with a date or `clear` for a
   deadline. These keys also start a new draft from the main workbench.
4. Press Enter for a final diff of just the included rows. Calendar
   overlaps are advisory. Issues block submission. Press Esc to go back
   without publishing, or `y` to apply the entire selection. Press `b`
   to check the updated day. To undo the batch, open the applied plan,
   press `u`, review the reverse diff and press `y`.

If the plan or its targets change during review, press `r` to read the
latest version. Skip obsolete changes and review the remaining selection.
After a lost reply, check shared plans and the workbench before trying
again. The terminal never retries automatically.

On the board, `a` and `x` open the separate add and finish forms. Each
has its own confirmation. Enter opens the selected work in Graph. See
[shared plan rules](day-plans.md) and [MCP tools](mcp-daily.md).

## From an empty Vault to the next piece of work

1. Enter `:add 设计草稿`. Saving selects the new work in Graph. The daemon
   prepares the default project and task when needed.
2. Enter `:after 发布说明`. The new work now depends on 设计草稿.
   Press Enter on the blocked row to inspect its prerequisites.
3. Highlight 设计草稿 and press `s`. Enter `09:00 10:00`. The review shows
   the date, offsets and any overlapping busy items. Esc returns to the
   same neighbor. Saving selects the new block in Day.
4. Use `:due 2026-12-21`, then `:move 11:00 12:00`. The deadline stays
   fixed. `:due --clear` removes the deadline and keeps the block.
5. Use `:done`. The result lists the work unlocked by this submission.
   Enter jumps to the first unlocked item in Graph. Esc returns to Day.

| Command or shortcut | Target and effect |
| --- | --- |
| `:add [title]` or Space then `n` | Create executable work |
| `:after [title]` | Create work with the focused unit as a prerequisite |
| `:inbox` | Show unfiled notes |
| `:inbox title`, `:capture [title]` or Space then `i` | Collect a note and select it in Inbox |
| `:file` or `:inbox file` | Turn the selected Inbox note into daily work. Use `:capture file` for a note named file |
| `:due [YYYY-MM-DD]` or `:due --clear` | Replace the deadline with a date or remove it |
| `:schedule [date] HH:MM HH:MM` | Add a block on the selected day or an explicit date |
| `:move [date] HH:MM HH:MM` | Replace the selected block, defaulting to its original start date |
| `:done` or Space then `x` | Finish the selected work and display actual unlocks |
| `:review` or Space then `b` | Find overdue, yesterday's unfinished and unscheduled work on the selected date |
| `:edit TITLE` | Rename the selected work. Bare `:edit` and `e` in the main view open the document in your source editor |
| `:depend [title or UUID]` | Add the given work as a prerequisite of the selected item |
| `:undepend [title or UUID]` | Remove that prerequisite. Check the arrow and both UUIDs before confirming |
| `:unschedule` | Remove the selected time block and keep the work and deadline |
| `:reopen` | Return a completed or cancelled item to To do. Its dependents may be blocked again |
| `:undo` | Inspect the last reversible edit on this work. Confirm with y, or Esc to cancel |

Open `:schedule` or `:move` without arguments for an input field. Use
`YYYY-MM-DD HH:MM YYYY-MM-DD HH:MM` across midnight. Unqualified times
use the configured workspace timezone at startup. `--timezone` changes
the calendar display. When these differ, the editor labels both zones.
Supply two RFC 3339 instants with explicit offsets for a repeated hour.
Busy overlaps are advisory. The daemon rechecks them at submission.

Day and Agenda use the exact selected interval. From Graph or Outline,
`:move` and `:unschedule` require exactly one block. For several blocks, select the intended
one in Day or Agenda. A work edit reads the first two rows of `show` for
the revision and block choice, regardless of dependency count.
An open review retains its target and revision across automatic refreshes.
After a rejection close the panel, reload and reopen the item. For an
unknown outcome check the Vault before retrying. The terminal never
repeats an unacknowledged submission automatically.

These daily edits require the default daemon Vault. The separate
`:deadline` and `:time-block` forms keep their original scope and controls.

## Returning the next day

Start with `mcb tui --review` to follow today across midnight. The date
advances after closing an open draft. Use `mcb tui --review --date 2026-12-18`
to pin a day, or Esc then `:today` to resume following today. See the
[shared rules and recovery checks](resume.md).

1. Use `:today` to switch to today or `:date 2026-12-19` for a fixed date,
   then `:review`. The day is interpreted in the workspace timezone. Each
   unfinished item appears once with all its matching reasons. A work item
   can be both overdue and unscheduled, even if it had a block yesterday.
   Unscheduled here means there is no block covering this day or a later day.
2. Select with j/k, arrows, Home/End or PgUp/PgDn. Press `m` to move the
   last block that finished yesterday, or `s` to keep it and add a new
   one. In Review, entering `10:00 11:00` uses the review date. Check
   both dates and offsets, then press y to save, or Esc to return to the
   selected row. Saving focuses the new interval in Day.
3. In Review, `d` changes the deadline, `e` edits the title, `x` finishes
   work, and Enter goes to the selected item in Graph. From Graph, Enter
   explains blockers and `:depend` or `:undepend` adjusts a direct edge.
   A title is resolved to a UUID before confirmation. Use the UUID to
   disambiguate duplicate titles.
4. Review keeps one dated snapshot. Press `r` to refresh after another
   editor or agent changes the work. Refresh retains the selected UUID
   while it still matches. An edit keeps the revision shown at selection.
   After a rejected confirmation from Review, `r` re-queries the list
   without repeating the submission. Check any unknown outcome before
   attempting another change.
5. To recover a removed block after restarting the daemon, select the
   same work in Graph, use `:undo` and inspect the proposed restoration.
   A newer incompatible edit invalidates the old undo. This operation
   preserves history and cannot reverse external effects.

## Inspect work dependencies

Open `mcb tui`. Type `:graph` and press Enter. Move to a work unit and
press Enter again to inspect its direct dependencies. From Day, Agenda,
Outline or Graph, `:why` opens the same panel on the focused work unit.

| Default keys | Action |
| --- | --- |
| `h` / `l` or ← / → | Focus prerequisites or dependents |
| `j` / `k` or ↓ / ↑ | Select a neighbor |
| Home / End | Jump to the first or last neighbor |
| Enter | Follow the selected link |
| `s` | Schedule a selected open neighbor in the daemon Vault |
| Esc | Go back one step, then return to the original view |
| `r` | Refresh or retry |

At 90 columns and 7 available body rows, both sides are visible. Smaller
terminals show one side at a time. The arrow counts show the totals on both
sides. A check mark means completed. A leading `!` marks an unfinished
prerequisite, including a cancelled prerequisite. Blockers appear first.
A work unit with no dependency blockers can still be completed or cancelled.
A dependent can have other blockers. Use the result of `mcb done` to see
which work was actually unlocked.

A connected TUI asks the daemon for the focused
UUID in the background. It reads all pages of that unit's `show` result,
checking the observation, revision, item and cursor before displaying
any edges. The graph overview can have a different version. The panel
uses its own observation for both the center and its neighbors.
A Vault change invalidates the panel, discards late replies and restores
the selected neighbor by UUID when available. An explicit external Vault
uses the local validated snapshot throughout.

## Replay the daily flow

On Linux with tmux, run the following from the repository root. The script
creates a temporary home and a private tmux socket. It prints captured
screens and checks cancellation, overlapping blocks, a stale move after a
concurrent CLI edit, exact focus after reordering, completion and timezones.

```sh
cargo build --locked -p mcbtodo --bin mcb -p mcbtodo-daemon --bin mcbtodo-daemon
PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH" bash crates/tui/smoke-daily.sh
PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH" bash crates/tui/smoke-daily.sh --resume
PATH="${CARGO_TARGET_DIR:-$PWD/target}/debug:$PATH" bash crates/tui/smoke-daily.sh --workbench
```

The second run creates yesterday's work, restarts the daemon, changes
Markdown during a move preview, checks rejection and recovery, then
exercises unscheduling, undo across restart, title and dependency edits,
completion, reopening and arranging the rest of the day.

The workbench run also needs `jq`. It opens an MCP draft, adjusts a
conflict, skips one row and races a CLI revision against the final review.
It applies the updated selection and reverses it after a daemon restart.
It also builds a second draft, changes one target in a Markdown editor,
excludes that row and verifies the external edit survives apply and undo.

## Try external completion with isolated data

Use a fresh temporary home and a copy of the repository fixture on Linux.
This walkthrough assumes `mcb` and `mcbtodo-daemon` are on PATH.

```sh
(
  set -eu
  home="$(mktemp -d)"
  export HOME="$home"
  echo "Use this HOME in the other terminal  $HOME"
  mcb init
  cp -R tests/fixtures/vault/projects "$HOME/.mcbtodo/vault/"
  mcbtodo-daemon &
  daemon=$!
  trap 'kill "$daemon" 2>/dev/null || true' EXIT
  for attempt in 1 2 3 4 5; do
    if mcb next >/dev/null 2>&1; then break; fi
    sleep 1
  done
  mcb next >/dev/null
  mcb tui --date 2026-11-25
)
```

In Graph, select 实现 Sv39 页表映射, press Enter, then `l` and Enter.
实现地址转换 has one blocker. In the other terminal, use the printed
temporary home and submit both items in reverse dependency order.

```sh
printf '%s\n' '实现地址转换' '实现 Sv39 页表映射' | HOME=/path/to/temporary/home mcb done --stdin
```

The panel stays on 实现地址转换, shows Done and No blockers, and marks
实现 Sv39 页表映射 as completed. Both work units belong to the batch.
Neither appears as newly unlocked work.
