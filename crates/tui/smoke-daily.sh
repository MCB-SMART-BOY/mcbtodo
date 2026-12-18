#!/usr/bin/env bash
# Run from a checkout with matching mcb and mcbtodo-daemon on PATH.
set -euo pipefail
scripts=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
home=$(mktemp -d /tmp/mcb-tui.XXXXXXXX)
for tool in mcb mcbtodo-daemon tmux; do
  command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; rmdir "$home"; exit 1; }
done
export HOME=$home XDG_CONFIG_HOME=$home/.config XDG_STATE_HOME=$home/state
export XDG_DATA_HOME=$home/data XDG_CACHE_HOME=$home/cache
export NO_COLOR=1 LANG=C.UTF-8 LC_ALL=C.UTF-8
unset TMUX
tm() { tmux -f /dev/null -S "$home/sock" "$@"; }
tui=work
send() { tm send-keys -t "$tui:0" "$@"; }
capture() { tm capture-pane -pt "$tui:0"; }
expect() {
  local i
  for ((i=0; i<120; ++i)); do
    if capture | grep -Fq -- "$1"; then
      if [[ -n ${2:-} ]]; then
        printf '\n--- %s ---\n' "$2"
        capture
      fi
      return
    fi
    sleep 0.05
  done
  echo "Missing text on terminal: $1" >&2
  capture >&2
  return 1
}
cleanup() {
  tm kill-server >/dev/null 2>&1 || :
  if [[ -n ${daemon:-} ]]; then
    kill "$daemon" 2>/dev/null || :
    wait "$daemon" 2>/dev/null || :
  fi
  rm -rf -- "$home"
}
trap cleanup EXIT
restart_service() {
  kill "$daemon"
  wait "$daemon" || :
  mcbtodo-daemon >>daemon.log 2>&1 &
  daemon=$!
  for _ in {1..100}; do
    if mcb next --ids >/dev/null 2>&1; then return; fi
    sleep 0.05
  done
  cat daemon.log >&2
  return 1
}
cd "$home"
mcb init
sed -i 's|^timezone.*|timezone = "Asia/Shanghai"|' "$XDG_CONFIG_HOME/mcbtodo/config.toml"
mcbtodo-daemon >daemon.log 2>&1 &
daemon=$!
for ((i=0; i<100; ++i)); do
  if mcb next >/dev/null 2>&1; then break; fi
  sleep 0.05
done
mcb next
if [[ ${1:-} == --resume ]]; then
  source "$scripts/smoke-resume.sh"
  exit 0
fi
if [[ ${1:-} == --workbench ]]; then
  source "$scripts/smoke-workbench.sh"
  exit 0
fi
tm new-session -d -s work -x 28 -y 6 -c "$HOME" 'mcb tui --date 2026-12-18'
expect ':add'
tm set-option -s exit-empty off
send Space End
expect '? help'
send Home
expect 'c create'
send n
expect 'Work title'
send '开始写草稿：跨部门研究论文请审阅'
expect '请审阅▏' 'Narrow editor'
send Escape
expect ':add'
tm resize-window -t work:0 -x 104 -y 15
send ':add 设计草稿' Enter y
expect 'Added'
send ':after 发布说明' Enter y
expect '[blocked]' 'Dependent'
send ':done' Enter
expect 'Blocked'
send Enter
expect 's schedule row' 'Dependencies'
send s
expect 'HH:MM'
send Escape
expect '› ! 设计草稿'
send s '09:00 10:00' Enter
expect 'Conflicts  0'
send y
expect '› 09:00–10:00'
send ':due 2026-12-20' Enter y
expect 'Due 2026-12-20'
send ':move 11:00 12:00' Enter
expect 'Conflicts  0' 'Preview'
mcb due 设计草稿 2026-12-21
send y
expect 'StaleRevision' 'Concurrent CLI update'
send Escape
expect '09:00–10:00'
send ':move 11:00 12:00' Enter
expect 'Due  2026-12-21'
send y
expect '› 11:00–12:00' 'After move'
send ':schedule 11:15 12:15' Enter
expect 'Conflicts  1' 'Overlap'
expect 'block · busy · 设计草稿'
expect '11:00 +08:00'
send Escape
expect '11:00–12:00'
if mcb show 设计草稿 | grep -Fq '11:15:00'; then exit 1; fi
send ':schedule 17:00 18:00' Enter y
expect '› 17:00–18:00'
send ':move 08:00 08:30' Enter y
expect '› 08:00–08:30' 'Multiple blocks'
expect '11:00–12:00'
mcb show 设计草稿 | grep -F 'due 2026-12-21'
send ':done' Enter y
expect 'Unlocked  1' 'Completion'
expect '→ 发布说明'
send Enter
expect '[done]' 'Continue'
mcb next | grep -F '发布说明'
send ':inbox 回访' Enter y
expect 'Captured'
send ':inbox file' Enter y
expect 'Added'
send ':due 2026-12-22' Enter y
expect 'Due 2026-12-22'
send ':due clear' Enter y
expect 'Due date cleared'
send q
tm new-session -d -s work2 -x 104 -y 15 -c "$HOME" 'mcb tui --date 2026-12-18 --timezone UTC'
tui=work2
expect ':add'
send ':add 工作区时间' Enter y
expect 'Added'
send ':schedule 10:00 10:30' Enter
expect 'Workspace Asia/Shanghai · Calendar UTC' 'Timezone override'
send y
expect '› 02:00–02:30'
send q
mcb show 工作区时间 | grep -F '10:00:00+08:00'
echo 'TUI daily smoke passed'
