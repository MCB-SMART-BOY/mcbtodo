#!/usr/bin/env bash
# Run a private daemon, terminal and GUI through a midnight without touching the host clock.
set -euo pipefail
for tool in mcb mcbtodo-daemon mcbtodo-gui cc Xvfb xdotool magick tmux jq;do command -v "$tool" >/dev/null;done
dir=$(mktemp -d /tmp/mcb-midnight.XXXXXXXX)
echo "Rollover logs and screenshots  $dir"
export HOME=$dir XDG_CONFIG_HOME=$dir/.config XDG_CACHE_HOME=$dir/.cache XDG_RUNTIME_DIR=$dir/run XDG_DATA_HOME=$dir/data XDG_STATE_HOME=$dir/state XDG_SESSION_TYPE=x11 LANG=C.UTF-8
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS TMUX
mkdir -m 700 "$dir/run"
cd "$dir"
session(){ tmux -f /dev/null -S "$dir/midnight" "$@"; }
stop_server(){ if [[ -n "${server:-}" ]];then kill "$server" 2>/dev/null || true;wait "$server" 2>/dev/null || true; server="";fi; }
cleanup(){
  session send-keys -t live:0 Escape q 2>/dev/null || :
  session send-keys -t pinned:0 Escape q 2>/dev/null || :
  session kill-server 2>/dev/null || :
  for p in "${gui:-}" "${display:-}";do if [[ -n "$p" ]];then kill "$p" 2>/dev/null || :;wait "$p" 2>/dev/null || :; fi;done
  stop_server
}
trap cleanup EXIT
# Shift only CLOCK_REALTIME for these disposable children. Preserve deadlines,
# polling, monotonic timers and filesystem timestamps.
cat >clock.c <<'C'
#define _GNU_SOURCE
#include <time.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <unistd.h>
int clock_gettime(clockid_t id,struct timespec *ts){
    int result=(int)syscall(SYS_clock_gettime,id,ts);
    if(!result && id==CLOCK_REALTIME) {
        const char *offset=getenv("MCB_TEST_OFFSET");
        const char *advance=getenv("MCB_TEST_SWITCH");
        if(offset)ts->tv_sec+=atoll(offset);
        if(advance && !access(advance,F_OK))ts->tv_sec+=300;
    }
    return result;
}
C
cc -Wall -Werror -shared -fPIC -o clock.so clock.c
export TZ=Asia/Shanghai MCB_TEST_SWITCH="$dir/advance"
MCB_TEST_OFFSET=$(($(date -d '2026-12-18 23:58:00' +%s) - $(date +%s)))
export MCB_TEST_OFFSET
mcb init
sed -i 's|^timezone.*|timezone = "Asia/Shanghai"|' "$XDG_CONFIG_HOME/mcbtodo/config.toml"
start_server(){
  env LD_PRELOAD="$dir/clock.so" mcbtodo-daemon >>daemon.log 2>&1 &
  server=$!
  for i in {1..100};do if mcb next --ids >/dev/null 2>&1;then return;fi; sleep .1;done
  cat daemon.log;exit 1
}
start_server
a=$(mcb add 完成实测报告 --ids)
mcb due "$a" 2026-12-18
mcb schedule "$a" 2026-12-18T23:00 2026-12-19T00:00
mcb add 跨夜值班
mcb schedule 跨夜值班 2026-12-18T23:30 2026-12-19T02:00
mcb review --json | jq -e '.data.date=="2026-12-18" and .total==0'
mcb today --json | jq -e '.data.date=="2026-12-18"'
Xvfb -displayfd 1 -screen 0 1400x900x24 -nolisten tcp >display &
display=$!
for i in {1..50};do if [[ -s display ]];then break;fi;sleep .1;done
export DISPLAY=":$(cat display)"
env LD_PRELOAD="$dir/clock.so" mcbtodo-gui --review >gui.log 2>&1 &
gui=$!
session new-session -d -s live -x 114 -y 20 -c "$HOME" "exec env LD_PRELOAD=$dir/clock.so mcb tui --review"
session new-session -d -s pinned -x 114 -y 20 -c "$HOME" "exec env LD_PRELOAD=$dir/clock.so mcb tui --review --date 2026-12-18"
session new-session -d -s draft -x 114 -y 20 -c "$HOME" "exec env LD_PRELOAD=$dir/clock.so mcb tui --review"
for i in {1..90}; do
  if win=$(xdotool search --onlyvisible --pid "$gui"|head -1) && [[ -n "$win" ]]; then break;fi;sleep .1
done
sleep 1
magick import -window "$win" before.png
session capture-pane -pt live >before.txt
head -1 before.txt | grep -F 'Review  2026-12-18'
# A draft must survive the rollover. Closing it should resume following today.
session send-keys -t draft:0 Escape
sleep .2
session send-keys -t draft:0 ':add' Enter 'Late draft'
sleep .3
session capture-pane -pt draft | grep -F 'Late draft'
echo "Advance isolated wall clocks by five minutes"
touch advance
sleep 3
mcb today --json|jq -e '.data.date=="2026-12-19"'
mcb review --json|tee review.json|jq -e --arg id "$a" '.data.date=="2026-12-19" and .total==1 and (.data.items[0]|.item.id==$id and .overdue and .yesterday and .unscheduled)'
session capture-pane -pt live >after.txt
session capture-pane -pt pinned >pinned.txt
magick import -window "$win" after.png
head -1 after.txt | grep -F 'Review  2026-12-19'
grep 'overdue' after.txt
head -1 pinned.txt | grep -F 'Review  2026-12-18'
if grep -q 'overdue' pinned.txt; then echo "Fixed date drifted at midnight" >&2; exit 1; fi
session capture-pane -pt draft | grep -F 'Late draft'
session send-keys -t draft:0 Escape
sleep .4
session capture-pane -pt draft >closed.txt
head -1 closed.txt | grep -F 'Day  2026-12-19'
session send-keys -t pinned:0 Escape
sleep .2
session send-keys -t pinned:0 ':today' Enter
sleep .3
session capture-pane -pt pinned | head -1 | grep -F 'Day  2026-12-19'
mcb unschedule "$a"
stop_server
start_server
mcb undo "$a" --preview
mcb undo "$a"
mcb review --json |jq -e '.total==1 and .data.items[0].yesterday'
mcb validate
echo 'Midnight check passed'
