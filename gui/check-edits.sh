#!/usr/bin/env bash
# Sourced by smoke-x11.sh after opening an isolated empty workspace and Xvfb.
[[ "${BASH_SOURCE[0]}" != "$0" && ( ${mode:-} == --edit || ${mode:-} == --resume || ${mode:-} == --plan ) && -n ${window:-} && -n ${gui:-} ]] ||
  { echo "Run bash gui/smoke-x11.sh --edit" >&2; exit 1; }

# Keep the original screenshots for visual review. IPC queries below assert
# actual outcomes, including the absence of a commit during preview.
shot() { capture "$1" >/dev/null; }
key() { xdotool key "$@"; sleep 0.35; }
click() { xdotool mousemove --window "$window" "$1" "$2" click 1 mousemove --window "$window" 10 10; sleep 0.35; }
paste() {
  printf %s "$1" | xclip -selection clipboard
  sleep 0.15
  key ctrl+a ctrl+v
}
check_work() {
  local data
  data=$(mcb show "$1" --json)
  if ! jq -e ".data | $2" <<<"$data" >/dev/null; then
    echo "Expected $2 in $data" >&2
    shot failure
    exit 1
  fi
}

if [[ $mode == --plan ]]; then
  source gui/check-plan.sh
  return 0
fi
if [[ $mode == --resume ]]; then
  source gui/check-resume.sh
  return 0
fi

first='编写交付说明'
child='提交复核'
note='整理发布记录'
shot empty
click 1138 29
xdotool type "q g d j k x"
key Escape
[[ -z "$(mcb next --ids)" ]]
key a
paste "$first"
shot create
key Return
check_work "$first" '.item.status == "todo" and .blocks == []'
key f
paste "$child"
key Return
check_work "$child" '.item.blocked and .prerequisites[0].title == "编写交付说明"'
shot blocked
key Escape
key d
paste '2026-12-20'
key Return
check_work "$first" '.item.deadline.value == "2026-12-20" and .blocks == []'
key s
key Return
shot preview
check_work "$first" '.blocks == []'
key Return
check_work "$first" '.blocks[0].when.start | contains("T09:00:")'
key m
shot shift
click 700 514
key Return
shot move
check_work "$first" '.blocks[0].when.start | contains("T09:00:")'
key Return
check_work "$first" '(.blocks | length) == 1 and (.blocks[0].when.start | contains("T09:30:")) and .item.deadline.value == "2026-12-20"'
key s
paste '2026-12-18 13:00'
key Tab
paste '14:00'
key Return
key Return
check_work "$first" '(.blocks | length) == 2'
key F8
key m
key j
shot pick
key Return
paste '2026-12-18 10:00'
key Tab
paste '11:00'
key Return
shot conflict
key ctrl+e
paste '2026-12-18 14:30'
key Tab
paste '15:30'
key Return
key Return
check_work "$first" '[.blocks[].when.start[11:16]] | sort == ["09:30","14:30"]'
shot two-blocks
key m
click 700 514
key Return
# Even after automatic refresh the open preview must keep its original revision.
mcb due "$first" 2026-12-21
sleep 2.5
key Return
shot stale
check_work "$first" '.item.deadline.value == "2026-12-21" and ([.blocks[].when.start[11:16]] | sort == ["09:30","14:30"])'
key Escape
key r
key d
key ctrl+d
key Return
check_work "$first" '.item.deadline == null and (.blocks | length) == 2'
key x
shot confirm
key Return
check_work "$first" '.item.status == "completed"'
check_work "$child" '.item.blocked == false'
shot unlocked
click 155 115
key d
key Return
check_work "$child" '.item.deadline.value == "2026-12-18"'
key c
paste "$note"
key Return
shot inbox
mcb inbox --json | jq -e '.items[0].title == "整理发布记录"' >/dev/null
key Return
key Return
mcb inbox --json | jq -e '.items == []' >/dev/null
check_work "$note" '.item.status == "todo"'
shot filed
echo "Edit check passed. Inspect the empty-to-unlock flow in $HOME."
