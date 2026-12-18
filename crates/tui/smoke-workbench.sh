#!/usr/bin/env bash
# Sourced only after smoke-daily has created its own HOME, daemon and tmux socket.
[[ ${BASH_SOURCE[0]} != "$0" && ${home:-} == /tmp/mcb-tui.* && ${HOME:-} == "$home" ]] ||
  { echo "Run bash crates/tui/smoke-daily.sh --workbench" >&2; exit 1; }
command -v jq >/dev/null
day=2026-12-19
report=$(mcb add 整理报告 --ids)
check=$(mcb add 校对数据 --ids)
send_id=$(mcb add 发送报告 --after "$report" --ids)
meeting=$(mcb add 周会 --ids)
mcb schedule "$meeting" "${day}T09:00" 10:00
mcb schedule "$report" 2026-12-18T13:00 14:00
mcb due "$report" 2026-12-18

# Use the default MCP connection. This script never supplies direct-write permission.
read_work() { mcb show "$1" --json | jq -ec '.data | {id:.item.id, expected_revision:.revision}'; }
changes=$(jq -cn --argjson report "$(read_work "$report")" --argjson check "$(read_work "$check")" \
  --argjson send "$(read_work "$send_id")" --arg day "$day" '[
    $report + {action:"schedule", start:($day + "T09:15"), end:"10:15"},
    $check + {action:"schedule", start:($day + "T11:00"), end:"11:45"},
    $send + {action:"due",date:$day}
  ]')
plan=$({
  echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"tui-smoke","version":"1"}}}'
  echo '{"jsonrpc":"2.0","method":"notifications/initialized"}'
  jq -cn --argjson edits "$changes" \
    '{jsonrpc:"2.0",id:2,method:"tools/call",params:{name:"daily_plan_draft",arguments:{edits:$edits}}}'
} | mcb mcp serve | jq -er 'select(.id==2) | .result.structuredContent.id')
state() { mcb plan show "$plan" --json | jq -e "$1" >/dev/null; }
empty_check() { mcb show "$check" --json | jq -e '.data.blocks==[]' >/dev/null; }
state '.status=="draft" and .source=="MCP" and (.conflicts | length)>0'
empty_check

tm new-session -d -s work -x 118 -y 21 -c "$HOME" "mcb tui --workbench --date $day"
expect "Timeline" "Today and one MCP draft"
expect "09:00–10:00"
expect "整理报告"
send p
expect "Draft  MCP"
send Enter
expect '! Conflict' "Agent plan with a calendar conflict"
tm resize-window -t work:0 -x 24 -y 5
expect 'Plan !' "Narrow plan with conflict indicator"
expect '整理报告'
send PageDown
expect '10:15'
tm resize-window -t work:0 -x 118 -y 21
send e '10:00 10:45' Enter
expect '10:45'
expect '0 conflicts'
send End Space
expect '2/3 included' "Two of three accepted"
state '.rows[2].selected==false'
send Enter
expect 'Apply selected changes?' "Final diff"
if capture | grep -Fq '发送报告'; then exit 1; fi
send Escape
expect 'Enter review'
empty_check

# A second client revises the same draft between review and confirmation.
send Enter
expect 'Apply selected changes?'
proof=$(mcb plan show "$plan" --json | jq -er .proof)
mcb plan revise "$plan" --proof "$proof" --time 2 "${day}T11:15" 11:55 >/dev/null
send y
expect 'CHECK' "Stale confirmation refused"
state '.status=="draft"'
empty_check
send r
expect 'Enter review'
send Enter
expect '11:55' "Reviewed current diff"
send y
expect 'Batch applied'
mcb show "$check" --json | jq -e '.data.blocks[0].when.start | contains("T11:15")' >/dev/null
mcb show "$send_id" --json | jq -e '.data.item.deadline == null' >/dev/null
state '.status=="applied"'
send b
expect '11:15–11:55' "Updated workbench"
restart_service
send p Enter u
expect 'Undo batch?' "Reverse diff"
send y
expect 'Batch undone'
state '.status=="undone"'
empty_check
mcb show "$report" --json | jq -e '(.data.blocks|length)==1 and .data.item.deadline.value=="2026-12-18"' >/dev/null

# Compose a second draft entirely from the workbench. Esc never publishes.
send b
expect 'Timeline'
send Home m '15:00 16:00' Enter
expect 'Draft saved'
send '+' Left Home d '2026-12-21' Enter
expect '2/2 included' "New TUI draft with an appended change"
send Enter
expect 'Apply selected changes?'
send Escape
expect 'Enter review'
send Escape
expect 'Draft  TUI'
send Escape
expect 'Timeline'
state '.status=="undone"'
empty_check
plan=$(mcb plan list --json | jq -er '.plans[] | select(.status=="draft" and .source=="TUI" and .selected==2) | .id')
state '.rows[1].title=="周会"'

# Change the Markdown in another editor after the preview. Exclude only its row.
send p Home Enter Enter
expect 'Apply selected changes?'
doc=$(find "$HOME/.mcbtodo/vault/projects" -name "$report.md" -print -quit)
printf '\nEdited elsewhere.\n' >>"$doc"
send y
expect 'CHECK'
state '.status=="draft" and (.issues|length)>0'
send r
expect '! Issue' 'External Markdown change needs review'
send Home Space
expect '1/2 included'
send Enter
expect 'Apply selected changes?'
send y
expect 'Batch applied'
mcb show "$meeting" --json | jq -e '.data.item.deadline.value=="2026-12-21"' >/dev/null
send u
expect 'Undo batch?'
send y
expect 'Batch undone'
state '.status=="undone"'
mcb show "$meeting" --json | jq -e '.data.item.deadline==null' >/dev/null
grep -q 'Edited elsewhere' "$doc"
mcb show "$report" --json | jq -e '(.data.blocks|length)==1 and (.data.blocks[0].when.start|contains("2026-12-18T13:00"))' >/dev/null
send b
expect 'Timeline'
send Escape
expect 'Day  2026-12-19'
send q
mcb validate
echo 'TUI shared planning smoke passed'
