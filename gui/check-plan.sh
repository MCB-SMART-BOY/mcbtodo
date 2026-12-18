#!/usr/bin/env bash
# Called by smoke-x11.sh with a private X display, a private HOME and a live daemon.
[[ ${BASH_SOURCE[0]} != "$0" && ${mode:-} == --plan && -n ${window:-} && -n ${gui:-} ]] ||
  { echo "Run bash gui/smoke-x11.sh --plan" >&2; exit 1; }

draft=$(mcb add 整理评审结论 --ids)
notes=$(mcb add 核对会议记录 --ids)
report=$(mcb add 发送评审报告 --after "$draft" --ids)
mcb due "$draft" 2026-12-17
mcb schedule "$draft" 2026-12-17T09:30 10:30
mcb schedule "$notes" 2026-12-17T13:00 14:00
mcb add 回访测试用户
mcb schedule 回访测试用户 2026-12-18T09:00 10:00
mcb add 同步项目进展
mcb schedule 同步项目进展 2026-12-18T13:00 13:30
mcb add 准备下周演示
mcb schedule 准备下周演示 2026-12-18T15:00 16:30
key r
shot morning
key Return
shot graph
key Escape
shot back

# Use a real default MCP stdio server without directly delegated writes.
original=$(mcb show "$draft" --json | jq -c '.data.blocks[0].when')
rev(){ mcb show "$1" --json | jq -r '.data.revision'; }
edits=$(jq -nc --arg a "$draft" --arg b "$notes" --arg c "$report" --arg ra "$(rev "$draft")" \
  --arg rb "$(rev "$notes")" --arg rc "$(rev "$report")" --argjson old "$original" '[
  {action:"move",id:$a,expected_revision:$ra,original:$old,start:"2026-12-18T09:30",end:"10:30"},
  {action:"schedule",id:$b,expected_revision:$rb,start:"2026-12-18T14:00",end:"15:00"},
  {action:"due",id:$c,expected_revision:$rc,date:"2026-12-19"}]')
{
  echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"gui-plan-check","version":"1"}}}'
  echo '{"jsonrpc":"2.0","method":"notifications/initialized"}'
  jq -nc --argjson edits "$edits" '{jsonrpc:"2.0",id:2,method:"tools/call",params:{name:"daily_plan_draft",arguments:{edits:$edits}}}'
} | mcb mcp serve >"$HOME/mcp.jsonl"
plan=$(jq -r 'select(.id==2).result.structuredContent.id' "$HOME/mcp.jsonl")
[[ -n "$plan" && "$plan" != null ]] || { cat "$HOME/mcp.jsonl" >&2; exit 1; }
show_plan(){ mcb plan show "$plan" --json; }
show_plan | jq -e '.source=="MCP" and .status=="draft" and (.conflicts|length)>0' >/dev/null
sleep 4
shot agent-draft
xdotool windowsize "$window" 480 570
sleep .3
key Tab
shot narrow-board
key p
shot narrow-plan
key Return
key Next
shot narrow-confirm
key Prior
key Escape Escape
key Tab Tab
xdotool windowsize "$window" 1200 780
sleep .3
key p
shot conflict
key e
paste 10:30
key Tab
paste 11:30
shot adjust
key Return
shot changed
show_plan | jq -e '.conflicts==[]' >/dev/null
key j j
key space
shot partial
show_plan | jq -e '[.rows[].selected]==[true,true,false]' >/dev/null
key Return
shot confirm
check_work "$draft" '.blocks[0].when.start|contains("12-17")'
key ctrl+Return
shot committed
show_plan | jq -e '.status=="applied"' >/dev/null
check_work "$draft" '.blocks[0].when.start|contains("12-18T10:30")'
check_work "$notes" '.blocks|length==2'
check_work "$report" '.item.deadline==null'
kill "$daemon"
wait "$daemon" || true
mcbtodo-daemon >>"$HOME/daemon.log" 2>&1 &
daemon=$!
for _ in {1..80}; do
  if mcb next >/dev/null 2>&1;then break;fi
  sleep .1
done
key p
key u
shot restore
key ctrl+Return
shot restored
show_plan | jq -e '.status=="undone"' >/dev/null
check_work "$draft" '.blocks[0].when.start|contains("12-17")'
check_work "$notes" '.blocks|length==1'

# Start a GUI draft and append a second time block in the same plan.
key r
key Home
key z
shot start
key Return
shot new
key a
paste 核对会议记录
key Tab
paste 16:30
key Tab
paste 17:00
key Return
shot appended
plan=$(mcb plan list --json | jq -er '.plans[]|select(.source=="GUI")|.id' | head -1)
show_plan | jq -e --arg id "$draft" '(.rows|length)==2 and .rows[0].id==$id' >/dev/null
key Return
mcb plan revise "$plan" --proof "$(show_plan|jq -r '.proof')" --only 1 >/dev/null
key ctrl+Return
shot concurrent
show_plan | jq -e '.status=="draft" and .rows[1].selected==false' >/dev/null
key r
key Return
document=$(grep -rl --include='*.md' '^# 整理评审结论$' "$HOME/.mcbtodo/vault/projects")
printf '\n手工修改的正文。\n' >> "$document"
key ctrl+Return
shot external
key r
shot outdated
show_plan | jq -e '.status=="draft" and (.issues|length)>0' >/dev/null
grep -F '手工修改的正文' "$document"
check_work "$draft" '.blocks|length==1'
check_work "$notes" '.blocks|length==1'

# After explicit reload, exclude just the stale row and keep the external edit.
key space
key j
key space
shot corrected
show_plan | jq -e '.issues==[] and [.rows[].selected]==[false,true]' >/dev/null
key Return
key ctrl+Return
show_plan | jq -e '.status=="applied"' >/dev/null
grep -F '手工修改的正文' "$document"
check_work "$draft" '.blocks|length==1'
check_work "$notes" '.blocks|length==2'

# Select the newly added time slot and follow it across removal and undo.
key Tab Tab
key End
shot timeline
key n
key Return
check_work "$notes" '.blocks|length==1'
key ctrl+z
shot same-work
key Return
check_work "$notes" '.blocks|length==2'
mcb validate
echo "Plan check passed. Inspect agent-draft, conflict, partial, confirm, committed, restore, concurrent and external in $HOME."
