#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
set -euo pipefail
bin=$(realpath "${1:-target/debug/mcbtodo}")
bin_dir=$(dirname "$bin")
daemon_bin=$(realpath "${2:-$bin_dir/mcbtodo-daemon}")
fixture=$(dirname "$(realpath "$0")")
repo=$(realpath "$fixture/../..")
record=$(mktemp -d "${TMPDIR:-/tmp}/mcbtodo-modal-pty.XXXXXXXX")
daemon_pid=
cleanup() {
  if [[ -n "$daemon_pid" ]]; then
    kill "$daemon_pid" 2>/dev/null || true
    wait "$daemon_pid" 2>/dev/null || true
  fi
  tmux -S "$record/tmux.sock" kill-server 2>/dev/null || true
  printf "Evidence: %s\n" "$record"
}
trap cleanup EXIT
sha256sum "$bin" "$daemon_bin" > "$record/binary.sha256"
pty=(tmux -f /dev/null -S "$record/tmux.sock")
keys() { "${pty[@]}" send-keys -t case1 "$@"; }
text() { keys -l -- "$1"; }
command_line() { text ":$1"; keys Enter; }
frame() {
  local name=$1 marker=$2
  for _ in {1..150}; do
    "${pty[@]}" capture-pane -p -t case1 > "$out/$name.screen"
    if rg -qF -- "$marker" "$out/$name.screen"; then
      "${pty[@]}" capture-pane -ep -t case1 > "$out/$name.ansi"
      printf '%s\t%s\n' "$name" "$marker"
      return
    fi
    sleep .04
  done
  echo "Timed out waiting for marker: $marker" >&2
  cat "$out/$name.screen" >&2
  return 1
}
start_daemon() {
  "${isolated[@]}" "$daemon_bin" >> "$out/daemon.log" 2>&1 &
  daemon_pid=$!
  for _ in {1..120}; do
    if "${entry[@]}" query --preset next --daemon --json > "$out/daemon-ready.json" 2> "$out/daemon-ready.stderr"; then
      return
    fi
    sleep .05
  done
  cat "$out/daemon.log" >&2
  return 1
}
stop_daemon() {
  if [[ -n "$daemon_pid" ]]; then
    kill "$daemon_pid" 2>/dev/null || true
    wait "$daemon_pid" 2>/dev/null || true
    daemon_pid=
  fi
}
start() {
  local name=$1 cols=$2 rows=$3 keymap_file=${4:-} mode=${5:-local}
  out=$record/$name
  mkdir -m 700 -p "$out/user/.config/mcbtodo" "$out/vault"
  isolated=(env -u NO_COLOR HOME="$out/user" XDG_CONFIG_HOME="$out/user/.config" XDG_STATE_HOME="$out/user/.local/state" TERM=xterm-256color)
  if [[ $name == default || $name == default-daemon || $name == legacy || $name == narrow ]]; then
    isolated+=(NO_COLOR=1)
  fi
  if [[ $mode == daemon ]]; then
    entry=("${isolated[@]}" "$bin")
    "${entry[@]}" init > "$out/init.log" 2>&1
    vault_dir="$out/user/.mcbtodo/vault"
    printf 'timezone = "Asia/Shanghai"\ntui_theme = "high-contrast"\n' > "$out/user/.config/mcbtodo/config.toml"
    if [[ -n "$keymap_file" ]]; then
      cp "$keymap_file" "$out/user/.config/mcbtodo/keymap.toml"
    fi
    start_daemon
  else
    vault_dir="$out/vault"
    printf 'tui_theme = "high-contrast"\n' > "$out/user/.config/mcbtodo/config.toml"
    if [[ -n "$keymap_file" ]]; then
      cp "$keymap_file" "$out/user/.config/mcbtodo/keymap.toml"
    fi
    if [[ $mode == fixture ]]; then
      cp -a "$repo/tests/fixtures/vault/." "$vault_dir/"
    fi
    entry=("${isolated[@]}" "$bin" --vault "$vault_dir" --timezone Asia/Shanghai)
  fi
  "${pty[@]}" new-session -d -x "$cols" -y "$rows" -s case1 bash -c \
    'exits=$1; shellpid=$2; shift 2; printf "%s\n" "$$" > "$shellpid"; "$@"; status=$?; printf "tui\t%s\n" "$status" >> "$exits"; exit "$status"' \
    _ "$out/exits.tsv" "$out/shell.pid" "${entry[@]}" tui --date 2026-11-28
}
stop() {
  local quit_key=${1:-q}
  text "$quit_key"
  for _ in {1..150}; do
    if ! "${pty[@]}" has-session -t case1 2>/dev/null; then
      [[ $(tail -n1 "$out/exits.tsv") == $'tui\t0' ]]
      stop_daemon
      return
    fi
    sleep .04
  done
  stop_daemon
  return 1
}
query() {
  local name=$1 mode=${2:-local} status=0
  if [[ $mode == daemon ]]; then
    "${entry[@]}" query --search "$title" --daemon --json > "$out/$name.json" || status=$?
  else
    "${entry[@]}" query --search "$title" --json > "$out/$name.json" || status=$?
  fi
  printf '%s\t%s\n' "$name" "$status" >> "$out/exits.tsv"
  return "$status"
}
queue_proposal() {
  local proposal_title=$1
  local req
  req=$(jq -cn --arg title "$proposal_title" '{
    jsonrpc: "2.0",
    id: 1,
    method: "tools/call",
    params: {
      _meta: {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {}
      },
      name: "propose_capture_task",
      arguments: {
        project_id: "10000000-0000-4000-8000-000000000001",
        title: $title,
        body: "Modal keymap PTY confirmation fixture."
      }
    }
  }')
  printf '%s\n' "$req" | "${entry[@]}" mcp serve | jq -er '.result.structuredContent.proposal_id'
}
walk() {
  local complete=$1 quit_key=${2:-q} mode=${3:-local} id rev rev2 item_md tui_pid status=0
  title='检查 cCjk café zq帮'
  keys Space c w
  frame 10-form 'New workitem'
  text '取消 cCjk zq帮'
  frame 11-cancel-draft '取消 cCjk zq帮'
  keys Escape
  frame 12-cancel-return 'Month'
  [[ -z $(find "$vault_dir" -type f -name '*.md' -print -quit) ]]
  keys Space c w
  frame 13-form 'New workitem'
  text "$title"
  frame 14-title "$title"
  keys Enter
  frame 15-saved 'WorkItem saved'
  query 16-captured "$mode"
  command_line 'work-item plan 2026-11-29T09:00:00+08:00 2026-11-29T09:30:00+08:00'
  frame 17-plan 'WorkItem · plan saved'
  frame 17-plan-row "$title"
  query 18-before "$mode"
  id=$(jq -er '.groups[0].rows[0].id' "$out/18-before.json")
  rev=$(jq -er '.groups[0].rows[0].revision' "$out/18-before.json")
  item_md="$vault_dir/work-items/$id.md"
  jq -e --arg id "$id" --arg rev "$rev" '[.groups[].rows[]] | length == 1 and (.[0] | .id == $id and .revision == $rev and .source == "native" and .status == "todo" and .parent_id == null and .project_id == null and .planned_start == "2026-11-29T09:00:00+08:00" and .planned_end == "2026-11-29T09:30:00+08:00")' "$out/18-before.json"
  printf '%s\t%s\n' "$id" "$rev" > "$out/selected-before.tsv"
  keys F4
  frame 19-actions "Complete WorkItem · $complete"
  keys Escape
  frame 20-back 'Outline'

  # Stale-screen single-key completion check:
  # Hold the TUI on the old observed revision, rewrite the WorkItem externally, queue the single
  # completion key, and resume -> must reject stale revision with zero extra disk writes.
  tui_pid=$(pgrep -P "$(cat "$out/shell.pid")" | head -n1)
  [[ -n "$tui_pid" ]]
  sleep 0.05
  kill -STOP "$tui_pid"
  "${entry[@]}" vault set-work-item-estimate --id "$id" --revision "$rev" --minutes 30 > "$out/external-edit.log"
  sha256sum "$item_md" > "$out/before-stale.sha256"
  query 20-external "$mode"
  rev2=$(jq -er '.groups[0].rows[0].revision' "$out/20-external.json")
  [[ "$rev2" != "$rev" ]]
  text "$complete"
  sleep 0.05
  kill -CONT "$tui_pid"
  frame 20-stale-reject 'WorkItem update failed'
  sha256sum "$item_md" > "$out/after-stale.sha256"
  cmp "$out/before-stale.sha256" "$out/after-stale.sha256"
  query 20-after-stale "$mode"
  jq -e --arg rev2 "$rev2" '.groups[0].rows[0] | .status == "todo" and .revision == $rev2 and .estimated_minutes == 30' "$out/20-after-stale.json"
  frame 20-refreshed '30 min'

  # Fresh single-key completion on the refreshed revision succeeds, and repeated presses write nothing.
  text "$complete"
  frame 21-completed 'WorkItem · completed'
  # The write acknowledgement can arrive before the asynchronous Outline row.
  frame 21-completed-row "$title  [completed]"
  sha256sum "$item_md" > "$out/after-complete.sha256"
  query 22-after "$mode"
  text "$complete$complete"
  frame 23-repeat 'already completed or cancelled'
  sha256sum "$item_md" > "$out/after-repeat.sha256"
  cmp "$out/after-complete.sha256" "$out/after-repeat.sha256"
  query 24-repeat "$mode"
  jq -se 'map(.groups[0].rows[0]) | .[0] as $before | .[1] as $after | $after.status == "completed" and $before.revision != $after.revision and ($before | del(.revision,.status,.readiness)) == ($after | del(.revision,.status,.readiness)) and $after == .[2]' \
    "$out/20-after-stale.json" "$out/22-after.json" "$out/24-repeat.json"
  keys F5
  text 'work.reopen'
  frame 25-palette 'Reopen WorkItem'
  keys Enter
  frame 26-reopened 'WorkItem · todo'
  command_line 'work-item complete'
  frame 27-prompt 'WorkItem · completed'
  "${entry[@]}" validate > "$out/validate.log" || status=$?
  printf 'validate\t%s\n' "$status" >> "$out/exits.tsv"
  (( status == 0 ))
  stop "$quit_key"
}

# 1. Default keymap (c) on independent local Vault under NO_COLOR=1.
start default 105 25 '' local
frame 01-month Month
! rg -q '\x1b\[([0-9]+;)*(3[0-9]|4[0-9]|9[0-9]|10[0-9])m' "$out/01-month.ansi"
walk c q local

# 2. Custom modal keymap (C, joint-replay compatible) on independent local Vault under high-contrast.
start custom 105 25 "$fixture/keymap.toml" local
frame 01-month Month
rg -q '\x1b\[[0-9;]*m' "$out/01-month.ansi"
keys z
frame 02-prefix 'z →'
keys Escape
frame 03-cancel Month
keys z x
frame 04-miss 'Unbound sequence z x'
keys z w
frame 05-week Week
keys z d
frame 06-day Day
keys z m
frame 07-month Month
keys v
text '帮'
frame 08-select-help 'Select · Month · Main'
rg -qF 'Space o   Browse available views' "$out/08-select-help.screen"
keys PageDown
frame 08-select-help-p2 'z w   Open the Agenda view'
keys Escape
keys z w
frame 08-select-override Agenda
keys z m
frame 09-month Month
keys Escape
frame 09-normal 'NORMAL'
keys Space o
frame 09-views 'w Week'
keys Escape
frame 09-space 'Actions'
keys Escape
frame 09-normal-month 'NORMAL'
text '帮'
frame 09-help 'Normal · Month · Main'
rg -qF 'Space o   Browse available views' "$out/09-help.screen"
rg -qF 'F5   Command Palette' "$out/09-help.screen"
keys PageDown
frame 09-help-p2 'z w   Open the Week view'
keys Escape
walk C q local

# 3. Default keymap (c) on isolated Daemon under NO_COLOR=1 (including stale-screen single-key rejection).
start default-daemon 105 25 '' daemon
frame 01-month Month
walk c q daemon

# 4. Custom modal keymap (C) on isolated Daemon under high-contrast (including stale-screen single-key rejection).
start custom-daemon 105 25 "$fixture/keymap.toml" daemon
frame 01-month Month
walk C q daemon

# 5. Command swap (q <-> r) on independent local Vault under high-contrast.
cat > "$record/swap.toml" <<'TOML'
[keys.normal]
q = "workspace.reload"
r = "app.quit"
TOML
start swap 105 25 "$record/swap.toml" local
frame 01-month Month
text 'q'
frame 02-swapped-reload 'Vault reloaded'
text '?'
frame 03-swap-help 'q   Reload vault'
rg -qF 'r   Exit the terminal session' "$out/03-swap-help.screen"
keys Escape
stop r

# 6. Real proposal confirmation + cancellation under custom modal keymap (high contrast).
start proposal 105 25 "$fixture/keymap.toml" fixture
frame 01-month Month
proposal_id=$(queue_proposal '提案 Café')
printf '%s\n' "$proposal_id" > "$out/proposal-id.txt"
keys F5
text 'proposal.open'
frame 02-palette 'AI proposals'
keys Enter
frame 03-list '提案 Café'
keys F4
frame 04-list-actions 'Review proposal'
keys Down Enter
frame 05-detail '提案 Café'
keys F4
frame 06-detail-actions 'Approve proposal'
keys Enter
frame 07-confirm-prompt "Type 'apply' to confirm:"
text 'nope'
keys Enter
frame 08-cancelled 'proposal was not confirmed'
[[ $("${entry[@]}" proposal show "$proposal_id" | jq -er '.status') == pending ]]
text 'a'
frame 09-confirm-again "Type 'apply' to confirm:"
text 'apply'
keys Enter
frame 10-applied 'Applied proposal'
[[ $("${entry[@]}" proposal show "$proposal_id" | jq -er '.status') == applied ]]
"${entry[@]}" outline > "$out/outline.txt"
rg -qF '提案 Café' "$out/outline.txt"
keys Escape
frame 11-back Month
stop q

# 7. Legacy [keys] compatibility without conversion (NO_COLOR=1).
cat > "$record/legacy.toml" <<'TOML'
[keys]
quit = "Q"
space = "空"
help = "帮"
TOML
start legacy 105 25 "$record/legacy.toml" local
frame 01-month Month
text '空'
frame 02-space 'AI proposals'
keys Escape
text '帮'
frame 03-help '空 a   Review AI proposals'
keys Escape
stop Q

# 8. Short & narrow 28×6 NO_COLOR terminal with Palette + Space override.
start narrow 28 6 "$fixture/keymap.toml" local
frame 01-month Month
keys F5
text 'view.week'
frame 02-palette 'Week · z w'
keys Enter
frame 03-week Week
keys Space o
frame 04-views 'Week'
keys Escape
frame 05-space 'Actions'
keys Escape
frame 06-week 'Week'
stop q

# 9. Prefix conflict rejects the entire file, falls back to defaults, shows diagnostic, and preserves bytes.
cat > "$record/conflict.toml" <<'TOML'
[keys.normal]
z = "view.week"
"z d" = "view.day"
TOML
start conflict 105 25 "$record/conflict.toml" local
frame 01-fallback 'Default keys active'
keys Space Enter F2
frame 02-diagnostic 'Keymap prefix conflict'
keys Escape
frame 03-settings 'Settings'
keys Escape
frame 04-space 'Actions'
keys Escape
frame 05-month 'Month'
cmp "$record/conflict.toml" "$out/user/.config/mcbtodo/keymap.toml"
stop q

# 10. Explicit Palette opt-out.
printf 'palette = false\n' > "$record/no-palette.toml"
start no-palette 105 25 "$record/no-palette.toml" local
frame 01-month Month
keys F5 Space
frame 02-space 'AI proposals'
keys Escape
text '?'
frame 03-help 'Space a   Review AI proposals'
! rg -qF 'Command Palette' "$out/03-help.screen"
keys Escape
stop q
