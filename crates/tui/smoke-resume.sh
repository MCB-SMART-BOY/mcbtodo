#!/usr/bin/env bash
# Sourced after setting up the temporary workspace, daemon and tmux helpers.
[[ "${BASH_SOURCE[0]}" != "$0" && ${home:-} == /tmp/mcb-tui.* && ${HOME:-} == "$home" ]] ||
  { echo "Run bash crates/tui/smoke-daily.sh --resume" >&2; exit 1; }

# Yesterday, one work item has three reasons to appear in the morning review.
id=$(mcb add 编写手册 --ids)
mcb schedule "$id" 2026-12-18T09:00 10:00
mcb due "$id" 2026-12-18
other=$(mcb add 准备插图 --ids)
mcb add 递交手册 --after "$id"
mcb add 已办事项
mcb done 已办事项
restart_service
tm new-session -d -s "$tui" -x 112 -y 15 -c "$HOME" 'mcb tui --date 2026-12-19'
expect ':review'
send Space b
expect '› 编写手册 · overdue 2026-12-18 · yesterday 09:00 · unscheduled' 'Morning after restart'
expect '递交手册 · blocked · unscheduled'
if capture | grep -Fq '已办事项'; then exit 1; fi
send m '10:00 11:00' Enter
expect 'New  2026-12-19 10:00'
expect 'Old  2026-12-18 09:00' 'Carry into today'
send Escape
expect '› 编写手册'
mcb show "$id" | grep -F '2026-12-18 09:00'
send m '10:00 11:00' Enter
expect 'New  2026-12-19 10:00'
doc=$(find "$HOME/.mcbtodo/vault/projects" -name "$id.md" -print -quit)
printf '\nExtra details from another editor.\n' >>"$doc"
send y
expect 'StaleRevision' 'An external editor changed the source'
send r
expect '› 编写手册'
send m '10:00 11:00' Enter
expect 'New  2026-12-19 10:00'
send y
expect '› 10:00–11:00' 'Today'
mcb show "$id" | grep -F '2026-12-19 10:00'
send ':unschedule' Enter
expect 'Remove only this time block'
send y
expect 'Time block removed'
if mcb show "$id" | grep -Fq '10:00:00'; then exit 1; fi
restart_service
send ':undo' Enter
expect 'History and external effects remain.' 'Preview the last edit before restoring'
expect '10:00'
send y
expect 'Edit undone' 'Restore a removed block after restart'
mcb show "$id" | grep -F '2026-12-19 10:00'
send ':edit 修订手册' Enter y
expect 'Renamed · 修订手册'
test "$(mcb show 修订手册 --ids)" = "$id"
send ':depend 准备插图' Enter
expect '准备插图 → 修订手册' 'Add a blocker by its reviewed UUID'
send y
expect 'Prerequisite added'
test "$(mcb why 修订手册 --ids)" = "$other"
send ':undepend 准备插图' Enter y
expect 'Prerequisite removed'
test -z "$(mcb why 修订手册 --ids)"
send ':done' Enter y
expect '→ 递交手册'
send Escape
expect 'Graph  2026-12-19'
send ':reopen' Enter
expect 'Dependents can become blocked'
send y
expect 'Reopened' 'Reopen and recheck the dependency'
test "$(mcb why 递交手册 --ids)" = "$id"
send ':due --clear' Enter y
expect 'Due date cleared'
send ':review' Enter
expect '准备插图 · unscheduled' 'Review after adjusting the day'
if capture | grep -Fq '修订手册'; then exit 1; fi
if ! capture | grep -Fq '› 准备插图'; then send End; fi
expect '› 准备插图'
send s '13:00 14:00' Enter y
expect '› 13:00–14:00'
send q
grep -F 'Extra details from another editor.' "$doc"
mcb validate
echo 'TUI next-day smoke passed'
