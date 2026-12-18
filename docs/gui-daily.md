# Plan and finish work on the desktop

The Linux desktop window uses the same default workspace and local Daemon
as `mcb`. Build the separate GPUI workspace from the repository root with
current stable Rust. The CLI and Daemon keep their own build so headless
installs do not compile a renderer.

```sh
cargo build --locked --workspace --bin mcb --bin mcbtodo-daemon
cargo build --locked --manifest-path gui/Cargo.toml
```

With your default workspace initialized and `mcbtodo-daemon` running,
open the window with `cargo run --locked --manifest-path gui/Cargo.toml`.
The window opens on today's workbench in the workspace timezone. Pass
`-- --date 2026-11-20` to pin a day, `-- --review` for unfinished work
or `-- --agenda --timezone Asia/Shanghai` for a six-week calendar with a
different display timezone.
The labels are in Chinese. Noto Sans CJK SC and Maple Mono NF CN are the
preferred fonts, with system fallback. The window respects the configured
TUI accent palette.

## Arrange the day with another person or an Agent

Press **W** to return to 工作台. The three columns answer different questions.

- **待处理** shows overdue work, yesterday's unfinished blocks and unplanned
  items, including blocked ones.
- **可执行** shows work you can start. An overdue task with its prerequisites
  satisfied appears in both columns. Selecting either copy highlights the other with **同一工作**. If it has several time blocks, only the selected block has the solid focus border.
- **时间轴** shows the day's actual calendar, including fixed appointments
  and deadlines. Saved drafts stay out of the calendar until you commit.

Use Tab to switch between nonempty columns and J/K to move within one.
Each column scrolls independently. A narrow window uses tabs. **H/L** move
between days and **T** returns to today. Enter opens a work item's graph.

1. Select work and press **Z** to propose a block, enter both times and save
   with Enter. **A** inside the plan adds another block by title or UUID.
   [Shared plans](day-plans.md) can contain up to 24 changes. To review a
   draft created by an [Agent via MCP](mcp-daily.md), the CLI or TUI, press **P**. This opens
   the latest plan. Use **←/→** for newer or older plans.
2. Select a row to compare the original and proposed values. **Space**
   or the row's check mark toggles inclusion. **E** adjusts a block, move,
   title or deadline. Short times use the proposed start date in the workspace
   timezone. Enter a full date and time to switch days. Use the minute
   buttons to shift both endpoints. An unschedule or prerequisite change can
   be accepted or skipped. The Daemon saves each revised draft immediately,
   so the other clients can pick up the changes even after you press Esc.
3. Resolve any blocking issues or skip the affected rows. Time overlaps
   appear as warnings. Press **Enter** to review only the selected changes.
   Scroll or use PgUp/PgDn for a long plan. **Ctrl-Enter** or the final
   confirmation button publishes them together. Esc returns to the review.
4. To undo a published plan, reopen it with **P**, check the reversed
   differences, press **U**, then **Ctrl-Enter**. This restores the whole
   published set and leaves skipped rows alone. A changed target can block
   undo. **Ctrl-Z** outside the plan is the separate single-item action.

The workbench checks for new plans every few seconds. An open review
keeps the exact version you saw. If another client revises the draft or
someone edits its Markdown during confirmation, press **R** in the panel,
recheck the changes and resolve any stale rows before confirming again.
After a lost response, reopen the plan and check both status and calendar
before retrying. Drafts and undo data survive a Daemon restart.

## Try the daily loop in an empty workspace

1. Press **A** or click 新建. Enter a title and press Enter.
   The service creates the default project and task on first use and
   selects the new work item. Alternatively, enter an existing task title
   or UUID. A new item with no time block is visible under 工作项.
2. Press **F** on that item, name its follow-up and press Enter. The new
   work item depends on the original UUID. Esc takes you back to the
   original. For several prerequisites, use **A** and enter comma-separated
   UUIDs or unique titles in 前置工作项. Use UUIDs for ambiguous titles
   or titles containing a comma.
3. Press **D**, enter a date such as `2026-12-20`, then save. To remove an
   existing deadline, use Ctrl-D or 清空 and save. This editor sets a
   calendar date. Saving over a precise deadline removes its time of day.
4. Press **S** to add a time block. Enter a start such as
   `2026-12-18 13:00`, then Tab and an end such as `14:00`. Enter a full
   date and time when crossing midnight. Local inputs and the preview use
   the workspace timezone, even if `--timezone` changes the agenda display.
   Use an RFC 3339 timestamp with offset for an ambiguous local time.
5. Press Enter to preview. Each busy overlap includes the title, type,
   abbreviated UUID and interval in the workspace timezone.
   Ctrl-E returns to the draft. Esc discards it. Enter confirms the preview
   and selects the saved block in 日程. Conflicts are advisory. The service
   checks again at commit and the result reports any overlaps.
6. To move that block, press **M**. From 工作项, **M** opens a time-ordered
   picker when there is more than one block. Choose with arrows and Enter,
   or click 移动 beside the exact interval. Adjust both endpoints with the
   minute and hour buttons or edit the fields. Review the old and new times
   before confirming. Other time blocks and the deadline stay in place.
7. Press **X** and confirm completion. The feedback area shows the work
   unlocked by that commit. Click a row or press **U** to open the first
   one. Ctrl-L dismisses the result. For blocked work, follow 查看前置 or
   **gd** to the first unfinished prerequisite.

For an idea that needs sorting, press **C**, type or paste the text and
press Enter. **I** opens 收件箱. Select an entry, then press Enter twice
to review and confirm 转为工作项. This creates executable work and removes
the entry from the pending list. Use Esc to back out before confirming.

The editor uses the desktop's single-line text controls. Tab and Shift-Tab
move between fields. While typing, workbench keys such as q and g are
ordinary text. The window keeps the draft and its original document
revision during automatic refresh. If a stale revision or an uncertain
write result prevents confirmation, close the form and refresh with R.
Inspect the workspace before attempting a new edit.

## Resume work the following day

Press **V** or **F6** for 继续. You can also launch
`mcbtodo-gui --review --date 2026-12-18` for a particular day, or use
`mcbtodo-gui --review` to follow today. The same query as `mcb review --date` lists
unfinished work once per UUID. Each row can have several reasons.

- 已过期 means that the local deadline date is before the selected date.
- 昨日未完成 marks work with a block whose last occupied instant was
  yesterday. An interval ending at midnight counts. A block extending
  into the selected day does not count as yesterday's block.
- 未排期 means there is no block touching the selected day or any later
  date. Yesterday's work can therefore also be unscheduled.

The review uses the workspace timezone printed above the list. **h** and
**l** or the date controls change the date within 继续. **T** returns to
today. When the window is following today, the workbench, agenda and review advance
after local midnight. An explicit `--date` or a manually selected date stays
pinned until **T**. While editing, rollover waits for the dialog to close.

On a row with 昨日未完成, **M** selects the latest block that ended
yesterday and opens a draft for the selected day. It preserves the local
start clock and elapsed duration. An ambiguous or missing local start
requires explicit input. Check both instants and the unchanged deadline
before confirming. **S** creates an additional block and leaves the
original in place. Moving a block does not resolve a missed deadline.
Use **D** if the deadline itself needs to change.

| Key | Action on the selected work item |
| --- | --- |
| E | Rename the Markdown heading. The UUID and notes stay intact. |
| N | Unschedule the selected block. Pick one when several are possible. |
| O | Return completed or cancelled work to Todo. Its successors may become blocked again. |
| B | Add an existing work item as a direct prerequisite. Enter a unique title or UUID. |
| Shift-B | Remove a direct prerequisite. In the graph, select a left-hand card first to prefill its UUID. |
| Ctrl-Z | Read the proposed undo for this work. Confirm with Enter or dismiss with Esc. |

Dependency editing resolves the prerequisite, shows its UUID and the arrow
from prerequisite to the focused work item, then asks for confirmation.
Ctrl-E revises the draft. The Daemon checks for cycles at submission.

Undo covers one eligible edit on one work item and may include an edit
from another client. It survives a Daemon restart. It preserves historical
events and does not reverse external effects. The confirmation is bound
to the observed revision and undo record. If an edit changes what would
be restored, open a fresh preview even when the work title looks identical.
After unscheduling, the work list keeps the same UUID selected so that the
next command cannot land on a neighboring calendar row.

## Find what is blocking an item

Select a time block in 日程 or open 工作项 to browse all WorkUnits,
including those with no calendar rows. The detail panel shows project,
task, title, UUID, status, deadline and the first four neighbors in each
direction. The arrows in 关系图 run from prerequisite to dependent.
The middle card is the current item. Select a card on either side to
center it. The date and selected occurrence survive a trip back through
the graph. In a narrow window the month grid folds away and the graph
uses two columns with the current item in the heading.

| Intent | Keyboard | Pointer |
| --- | --- | --- |
| Switch views | F6, F7, F8, F9 | 继续, 日程, 工作项, 关系图 |
| Move by day, month, or return to today | h / l, PgUp / PgDn, t | Date, week row, month arrows or 今天 |
| Choose a row or neighbor | j / k, arrows, Home / End | Select a row or scroll the list |
| Enter the graph | Enter or F9 | Double-click a WorkUnit or use 查看关系图 |
| Focus a graph side | h / l or left / right | Scroll each side separately |
| Follow a link | Enter, gd for first prerequisite, gr for first dependent | Click the card or the link in the inspector |
| Go back one step | Esc or Ctrl-O | 返回 |
| Refresh or retry | r or F5 | 刷新 |
| Start, pause, resume or stop the focus timer | Ctrl-T, Ctrl-Shift-T to stop | 开始, 暂停, 继续 or 停止 |
| Quit | q | Close the window |

An incomplete prerequisite, including a cancelled one, counts as a
blocker. A completed item can still be listed as a neighbor. The graph
shows direct edges only. Use the [completion receipt](complete-pipelines.md)
for the actual set of newly unlocked items.

## Data and limitations

The workbench loads one day with its work revisions in one Daemon request.
It defers the six-week overview until you leave the workbench. The pending
and executable lists can act directly on the observed work. The timeline
checks work details against the same revision before enabling edits.

Calendar and graph overview rows come from the shared Daemon views
protocol. Refresh reuses the last version for the same six-week window.
The calendar index is rebuilt on version or window changes. Slot selection
uses UUID, calendar kind and occurrence. If the exact occurrence was moved
or removed, the window looks for the same UUID and kind on that day, then
falls back to a time block or the first available row.

The inspector reads a complete, independently checked observation of the
selected WorkUnit through the same client as the [TUI](tui-daily.md).
The calendar and inspector can observe different revisions during a write.
The two-second background tick polls the timer and the Daemon's Vault
change marker. A changed marker or a reconnect triggers an overview and
detail refresh. Without watcher coverage use R to recheck external edits. A failed overview refresh leaves the last available
data on screen and shows the error.

The graph shows the selected time block, or the first one visible in the
loaded six weeks for that UUID. 本期未排时间块 only describes that window.
Calendar events, activity periods and Task occurrences have no WorkUnit
dependency view. In the graph, commands apply to the center item. Enter
centers a selected neighbor. Timer controls operate on the real Daemon
focus session. Single-item forms remain in memory until saved.
Desktop plans currently start with time blocks. The CLI and MCP can draft
other kinds of changes for desktop review. The window has no batch
completion or drag-to-reschedule.

## Repeat the Linux window check

With the default build directories, Xvfb, xdotool and ImageMagick 7 installed,
run the following from the repository root. For custom target directories,
put the corresponding debug directories on PATH.

```sh
cargo test --locked --manifest-path gui/Cargo.toml
cargo clippy --locked --manifest-path gui/Cargo.toml --all-targets -- -D warnings
PATH="$PWD/target/debug:$PWD/gui/target/debug:$PATH" bash gui/smoke-x11.sh
PATH="$PWD/target/debug:$PWD/gui/target/debug:$PATH" bash gui/smoke-x11.sh --edit
PATH="$PWD/target/debug:$PWD/gui/target/debug:$PATH" bash gui/smoke-x11.sh --resume
PATH="$PWD/target/debug:$PWD/gui/target/debug:$PATH" bash gui/smoke-x11.sh --plan
```

The [check](../gui/smoke-x11.sh) starts an isolated X server and a Daemon
under a temporary home with a copy of the Rust OS fixture. It tests keyboard
navigation from 实现 Sv39 页表映射 to 实现地址转换, compares the restored
agenda and mouse-opened graph with their keyboard counterparts, and submits
a reverse-order `mcb done --stdin` batch in that temporary workspace.
The script prints the screenshot directory. Inspect `after-batch.png` for
both items marked 已完成 after automatic refresh. R must show the same image. The script checks pixel equality
and differences, so status text still needs visual inspection.

The [editing check](../gui/check-edits.sh) also requires xclip and jq.
It starts from an empty isolated Vault, pastes Chinese titles, creates a
dependent item, sets and removes a deadline, schedules two blocks, moves
one, checks stale preview rejection after a concurrent CLI write, completes
the prerequisite, opens the unlocked item, and files an inbox note.
It verifies persisted results through the CLI and saves screenshots for
review. Inspect `conflict.png`, `stale.png` and `unlocked.png` in particular.
The script targets the default 1200 × 780 X11 window.

The [next-day check](../gui/check-resume.sh) uses the same X11 setup and
dependencies. It changes the selected date, moves yesterday's block,
unschedules it, restarts the Daemon, restores the block, renames the
item, adds and removes a dependency, completes and reopens the work.
The check modifies a real Markdown document while the editor is open,
then verifies that the stale title cannot overwrite that change. A second
test changes the title twice before undo confirmation and checks that
only a fresh preview can be applied. Inspect `review.png`, `carry.png`,
`undo.png`, `dependency.png`, `reblocked.png`, `stale-rename.png` and
`stale-undo.png` in the printed temporary directory. The script also captures
`narrow-review.png` at 480 × 570 before restoring the default window size.

The [shared plan check](../gui/check-plan.sh) uses the same dependencies.
It starts with a new Vault, gets a real three-row draft from the MCP
stdio server, adjusts a conflicting move, skips a deadline, commits two
rows and undoes both after restarting the Daemon. It also creates and
extends a draft on the desktop and verifies that a concurrent CLI revision
and a direct Markdown edit each prevent publication from the old preview.
It skips that changed work, publishes the unaffected row, then removes and
restores the same time block from the timeline.
Inspect `agent-draft.png`, `narrow-confirm.png`, `conflict.png`, `partial.png`,
`confirm.png`, `committed.png`, `restore.png` and `outdated.png`.
