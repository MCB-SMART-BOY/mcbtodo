#!/usr/bin/env bash
# Shared isolated X server, daemon, CLI helpers and focused GPUI window.
[[ ${BASH_SOURCE[0]} != "$0" && ${mode:-} == --resume && -n ${window:-} ]] ||
  { echo "Run bash gui/smoke-x11.sh --resume" >&2; exit 1; }

draft=$(mcb add 整理评审结论 --ids)
dep=$(mcb add 核对会议记录 --ids)
mcb add 发送报告 --after "$draft"
mcb due "$draft" 2026-12-17
mcb schedule "$draft" 2026-12-17T09:30 10:45
mcb schedule "$dep" 2026-12-17T13:00 14:00
mcb review --date 2026-12-18 --json | jq -e '
  .data.items|length == 3 and .[0].overdue and .[0].yesterday and .[0].unscheduled' >/dev/null
key r
key h
shot yesterday
key l
key Home
shot review
xdotool windowsize "$window" 480 570
shot narrow-review
xdotool windowsize "$window" 1200 780
sleep .35
key m
key Return
shot carry
check_work "$draft" '(.blocks|length)==1 and (.blocks[0].when.start|contains("2026-12-17T09:30"))'
key Return
check_work "$draft" '(.blocks|length)==1 and (.blocks[0].when.start|contains("2026-12-18T09:30")) and (.blocks[0].when.end|contains("T10:45")) and .item.deadline.value=="2026-12-17"'
key n
shot unschedule
key Return
check_work "$draft" '.blocks==[] and .item.deadline.value=="2026-12-17"'

# The undo record and UI target identity survive restarting the daemon.
kill "$daemon"
wait "$daemon" || true
mcbtodo-daemon >>"$HOME/daemon.log" 2>&1 &
daemon=$!
for _ in {1..80}; do
  if mcb next >/dev/null 2>&1; then break; fi
  sleep 0.1
done
mcb next >/dev/null
key r
key ctrl+z
shot undo
key Return
check_work "$draft" '(.blocks|length)==1 and (.blocks[0].when.start|contains("2026-12-18T09:30"))'
key e
paste 发布会议纪要
key Return
check_work "$draft" '.item.title=="发布会议纪要"'
key b
paste 核对会议记录
key Return
shot dependency
check_work "$draft" '.prerequisites==[]'
key Return
check_work "$draft" ".item.blocked and .prerequisites[0].id==\"$dep\""
key F9
key shift+b
key Return
key Return
check_work "$draft" '.prerequisites==[] and (.item.blocked|not)'
key x
key Return
check_work "$draft" '.item.status=="completed"'
key o
shot reopen
key Return
check_work "$draft" '.item.status=="todo"'
check_work 发送报告 '.item.blocked'
shot reblocked

# Change the actual Markdown without going through the application.
key e
paste 过期草稿
document=$(grep -rl --include='*.md' '^# 发布会议纪要$' "$HOME/.mcbtodo/vault/projects")
sed -i 's/^# 发布会议纪要$/# 外部修订后的纪要/' "$document"
sleep 2.5
key Return
shot stale-rename
check_work "$draft" '.item.title=="外部修订后的纪要"'
key Escape
key r
key v
shot refreshed-review
# A later pair of edits can restore the exact same bytes while changing
# what Undo would mean. The frozen preview must still be refused.
key j
key e
paste 校正会议记录
key Return
check_work "$dep" '.item.title=="校正会议记录"'
first_revision=$(mcb show "$dep" --json | jq -r '.data.revision')
key ctrl+z
shot undo-rename
mcb edit "$dep" 临时新标题
mcb edit "$dep" 校正会议记录
[[ "$first_revision" == "$(mcb show "$dep" --json | jq -r '.data.revision')" ]]
key Return
shot stale-undo
check_work "$dep" '.item.title=="校正会议记录"'
key Escape
key r
key ctrl+z
shot latest-undo
key Return
check_work "$dep" '.item.title=="临时新标题"'
mcb validate
echo "Resume check passed. Inspect review, carry, dependency, reblocked and stale-rename in $HOME."
