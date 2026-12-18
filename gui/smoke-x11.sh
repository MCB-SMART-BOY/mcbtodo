#!/usr/bin/env bash
# Exercise the actual GPUI window and real IPC without using the desktop or user Vault.
set -euo pipefail
cd "$(dirname "$0")/.."
mode=${1:-browse}
tools=(Xvfb xdotool magick mcbtodo-daemon mcb mcbtodo-gui)
if [[ $mode == --edit || $mode == --resume || $mode == --plan ]]; then tools+=(xclip jq); fi
for tool in "${tools[@]}"; do
  command -v "$tool" >/dev/null || { echo "Missing $tool" >&2; exit 1; }
done
export HOME
HOME="$(mktemp -d)"
echo "Isolated test home and screenshots  $HOME"
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS
export XDG_RUNTIME_DIR="$HOME/run" XDG_CONFIG_HOME="$HOME/.config" XDG_CACHE_HOME="$HOME/.cache" XDG_SESSION_TYPE=x11
mkdir -m 700 "$XDG_RUNTIME_DIR"
mcb init
if [[ $mode == --edit || $mode == --resume || $mode == --plan ]]; then
  sed -i 's|^timezone.*|timezone = "Asia/Shanghai"|' "$XDG_CONFIG_HOME/mcbtodo/config.toml"
  day=2026-12-18
else
  cp -R tests/fixtures/vault/projects "$HOME/.mcbtodo/vault/"
  day=2026-11-20
fi
cleanup() {
  for pid in "${gui:-}" "${daemon:-}" "${server:-}"; do
    if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; fi
  done
}
trap cleanup EXIT
Xvfb -displayfd 1 -screen 0 1400x900x24 -nolisten tcp >"$HOME/display" &
server=$!
mcbtodo-daemon >"$HOME/daemon.log" 2>&1 &
daemon=$!
for _ in {1..80}; do
  if [[ -s "$HOME/display" ]] && mcb next >/dev/null 2>&1; then break; fi
  sleep 0.1
done
[[ -s "$HOME/display" ]]
mcb next >/dev/null
export DISPLAY=":$(cat "$HOME/display")"
args=(--timezone Asia/Shanghai --date "$day")
case $mode in
  --resume) args+=(--review) ;;
  --plan) ;;
  *) args+=(--agenda) ;;
esac
mcbtodo-gui "${args[@]}" >"$HOME/gui.log" 2>&1 &
gui=$!
for _ in {1..80}; do
  if window=$(xdotool search --onlyvisible --pid "$gui" | head -1) && [[ -n "$window" ]]; then break; fi
  sleep 0.1
done
xdotool windowfocus "$window"
capture() {
  sleep 0.6
  magick import -window "$window" "$HOME/$1.png"
  magick identify -format '%#' "$HOME/$1.png"
}
if [[ $mode == --edit || $mode == --resume || $mode == --plan ]]; then
  source gui/check-edits.sh
  exit 0
fi
day=$(capture day)
xdotool key Return
graph=$(capture graph)
[[ "$day" != "$graph" ]]
xdotool key j Return
dependent=$(capture dependent)
[[ "$graph" != "$dependent" ]]
xdotool key Escape Escape
[[ "$day" == "$(capture back)" ]]
xdotool mousemove --window "$window" 315 28 click 1 mousemove --window "$window" 10 10
[[ "$graph" == "$(capture graph-click)" ]]
printf '%s\n' '实现地址转换' '实现 Sv39 页表映射' | mcb done --stdin
for _ in {1..12}; do
  [[ "$graph" != "$(capture updated)" ]] && break
done
[[ "$graph" != "$(capture after-batch)" ]]
xdotool key r
[[ "$(capture refreshed)" == "$(magick identify -format '%#' "$HOME/after-batch.png")" ]]
echo "Test passed. Inspect day, graph, dependent and after-batch in $HOME."
