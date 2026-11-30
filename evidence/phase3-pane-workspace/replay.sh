#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
set -euo pipefail
repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
bin=$(realpath "${1:-$repo/target/debug/mcbtodo}")
daemon_bin=$(realpath "${2:-$(dirname "$bin")/mcbtodo-daemon}")
record=$(mktemp -d "${TMPDIR:-/tmp}/mcbtodo-pane-pty.XXXXXXXX")
pty=(tmux -f /dev/null -u -S "$record/tmux.sock")
daemon_pid=
cleanup() {
    if [[ -n $daemon_pid ]]; then
        kill -CONT "$daemon_pid" 2>/dev/null || true
        kill "$daemon_pid" 2>/dev/null || true
        wait "$daemon_pid" 2>/dev/null || true
    fi
    "${pty[@]}" kill-server 2>/dev/null || true
    printf 'Evidence: %s\n' "$record"
}
trap cleanup EXIT
git -C "$repo" rev-parse HEAD > "$record/source.sha"
git -C "$repo" status --porcelain > "$record/source.status"
sha256sum "$bin" "$daemon_bin" > "$record/binary.sha256"
keys() {
    printf '%s\tkey %s\n' "$(date +%s%N)" "$*" >> "$out/keys.tsv"
    "${pty[@]}" send-keys -t pane "$@"
}
text() { keys -l -- "$1"; }
prompt() { text ":$1"; keys Enter; }
frame() {
    local name=$1 marker=$2
    for _ in {1..160}; do
        "${pty[@]}" capture-pane -p -t pane > "$out/$name.screen"
        if rg -Fq -- "$marker" "$out/$name.screen"; then
            "${pty[@]}" capture-pane -ep -t pane > "$out/$name.ansi"
            printf '%s\t%s\t%s\n' "$(date +%s%N)" "$name" "$marker" >> "$out/frames.tsv"
            return
        fi
        sleep .035
    done
    printf 'Timed out waiting for %s in %s\n' "$marker" "$name" >&2
    cat "$out/$name.screen" >&2
    return 1
}
query() { "${entry[@]}" query "${route[@]}" --search "$2" --json > "$out/$1.json"; }
row() { jq -er '[.groups[].rows[]] | if length == 1 then .[0] else error("expected one row") end' "$out/$1.json"; }
start() {
    local mode=$1 theme=$2 color=$3
    out=$record/$mode-$theme-$color
    mkdir -m 700 -p "$out/user/.config/mcbtodo" "$out/vault" "$out/runtime"
    cat > "$out/editor-probe" <<'EOF'
#!/bin/sh
touch "$(dirname "$0")/editor-invoked"
exit 1
EOF
    chmod 700 "$out/editor-probe"
    isolated=(env -u NO_COLOR HOME="$out/user" XDG_CONFIG_HOME="$out/user/.config" XDG_STATE_HOME="$out/user/.local/state" XDG_RUNTIME_DIR="$out/runtime" TERM=xterm-256color LC_ALL=C.UTF-8)
    isolated+=(VISUAL="$out/editor-probe" EDITOR="$out/editor-probe")
    if [[ $color == mono ]]; then isolated+=(NO_COLOR=1); fi
    entry=("${isolated[@]}" "$bin")
    route=()
    vault_dir=$out/vault
    if [[ $mode == daemon ]]; then
        "${entry[@]}" init > "$out/init.log" 2>&1
        vault_dir=$out/user/.mcbtodo/vault
        route=(--daemon)
    else
        entry+=(--vault "$vault_dir" --timezone Asia/Shanghai)
    fi
    printf 'timezone = "Asia/Shanghai"\ntui_theme = "%s"\n' "$theme" > "$out/user/.config/mcbtodo/config.toml"
    if [[ $mode == daemon ]]; then
        "${isolated[@]}" "$daemon_bin" > "$out/daemon.log" 2>&1 &
        daemon_pid=$!
        for _ in {1..120}; do
            if query ready probe 2> "$out/ready.stderr"; then break; fi
            sleep .05
        done
        [[ -s $out/ready.json ]]
    fi
    printf '%q ' "${entry[@]}" tui --date 2026-11-29 > "$out/command.sh"
    "${pty[@]}" new-session -d -x 110 -y 52 -s pane bash -c \
      'log=$1; shift; "$@"; status=$?; printf "tui\t%s\n" "$status" >> "$log"; exit "$status"' \
      _ "$out/exits.tsv" "${entry[@]}" tui --date 2026-11-29
}
stop() {
    keys q
    for _ in {1..120}; do
        if ! "${pty[@]}" has-session -t pane 2>/dev/null; then
            [[ $(tail -n 1 "$out/exits.tsv") == $'tui\t0' ]]
            if [[ -n $daemon_pid ]]; then
                local status=0
                kill "$daemon_pid"
                wait "$daemon_pid" || status=$?
                printf 'daemon\t%s\n' "$status" >> "$out/exits.tsv"
                daemon_pid=
            fi
            return
        fi
        sleep .04
    done
    return 1
}
capture() {
    local label=$1 title=$2
    keys n
    frame "$label-form" 'New workitem'
    text "$title"
    keys Enter
    frame "$label-saved" 'WorkItem saved'
    frame "$label-visible" "$title"
}
pending_query() {
    [[ -n $daemon_pid ]] || return 0
    # Stop the actual Daemon after readiness. The PTY must stay interactive
    # while both the superseded and the replacement query await a reply.
    kill -STOP "$daemon_pid"
    printf '%s\tDaemon stopped\n' "$(date +%s%N)" >> "$out/keys.tsv"
    keys s Home Enter
    frame pending-all 'Loading WorkItems…'
    keys F5
    frame pending-palette 'Command Palette'
    keys Escape
    frame pending-return 'Loading WorkItems…'
    keys 2
    frame pending-tree '▶[2] Tree'
    keys s End Enter
    frame pending-latest '实验 [experiment] (0)'
    kill -CONT "$daemon_pid"
    printf '%s\tDaemon resumed\n' "$(date +%s%N)" >> "$out/keys.tsv"
    frame pending-replied '实验 [experiment] (1)'
    keys 1
    frame pending-list '▶[1] List'
}
walk() {
    local personal='个人 café 检查' id rev file
    local project='研究计划 Ferrum' parent='实验总纲' child='数据分析' leaf='复现实验' child_id parent_id project_id leaf_id
    frame 01-home Month
    keys Space u s
    frame 02-tasks '▶[1] List'
    keys n
    frame 03-capture-open 'New workitem'
    text '临时草稿取消'
    keys Escape
    frame 04-capture-cancel '▶[1] List'
    [[ -z $(find "$vault_dir" -name '*.md' -print -quit) ]]
    capture 05-quick "$personal"
    query 06-before "$personal"
    id=$(row 06-before | jq -r .id)
    file=$vault_dir/work-items/$id.md
    row 06-before | jq -e '.project_id == null and .parent_id == null and .status == "todo"'

    keys p Tab Tab Tab
    frame 07-deadline 'Deadline (4/7)'
    text '2026-11-30'
    keys Enter
    frame 08-deadline-saved 'properties saved'
    frame 08-deadline-selection "> ○ [N] $personal"
    query 09-planned "$personal"
    jq -se 'map(.groups[0].rows[0]) | .[0] as $a | .[1] as $b | $a.revision != $b.revision and ($a|del(.revision,.deadline)) == ($b|del(.revision,.deadline)) and $b.deadline.value == "2026-11-30"' "$out/06-before.json" "$out/09-planned.json"
    prompt 'work-item plan 2026-11-30T09:00:00+08:00 2026-11-30T09:30:00+08:00'
    frame 09-time-planned 'WorkItem · plan saved'
    frame 09-time-selection "> ○ [N] $personal"
    query 09-scheduled "$personal"
    row 09-scheduled | jq -e --arg id "$id" \
        '.id == $id and .project_id == null and .planned_start == "2026-11-30T09:00:00+08:00" and .planned_end == "2026-11-30T09:30:00+08:00" and .deadline.value == "2026-11-30"'

    keys c
    frame 10-completed 'WorkItem · completed'
    frame 10-completed-row "> ● [N] $personal"
    cp "$file" "$out/10-completed.md"
    keys c c
    frame 11-repeat 'already completed or cancelled'
    cmp "$file" "$out/10-completed.md"
    prompt 'work-item history'
    frame 11-history '1. Completed'
    rg -qF '+08:00' "$out/11-history.screen"
    ! rg -qF '2. ' "$out/11-history.screen"
    keys Escape
    frame 11-history-back "> ● [N] $personal"
    keys u
    frame 12-undo 'Undo WorkItem'
    keys Escape
    frame 13-cancel '▶[1] List'
    cmp "$file" "$out/10-completed.md"
    keys u Enter
    frame 14-undone 'Undone · todo → completed'
    frame 14-active "> ○ [N] $personal"
    query 14-restored "$personal"
    jq -se 'map(.groups[0].rows[0] | del(.revision)) | .[0] == .[1]' "$out/09-scheduled.json" "$out/14-restored.json"
    keys F4
    frame 14-history-actions 'WorkItem History'
    keys Down Down Down Enter
    frame 14-history '2. Reopened'
    rg -qF '1. Completed' "$out/14-history.screen"
    keys Escape
    frame 14-history-back "> ○ [N] $personal"

    keys c
    frame 15-complete-again 'WorkItem · completed'
    frame 15-complete-reply "> ● [N] $personal"
    keys u
    frame 16-undo-bound 'Undo WorkItem'
    query 16-before-external "$personal"
    rev=$(row 16-before-external | jq -r .revision)
    "${entry[@]}" vault set-work-item-estimate --id "$id" --revision "$rev" --minutes 31 > "$out/16-external.log"
    cp "$file" "$out/16-external.md"
    keys Enter
    frame 17-undo-stale 'Undo failed · Revision changed'
    cmp "$file" "$out/16-external.md"
    frame 17-selection "> ● [N] $personal"

    keys F5
    text 'work.properties'
    frame 18-palette 'Edit WorkItem properties'
    keys Escape
    frame 19-palette-return "> ● [N] $personal"
    keys F5
    text 'work.properties'
    keys Enter Delete
    text '应保留的冲突草稿'
    frame 20-draft '应保留的冲突草稿'
    query 20-pre-conflict "$personal"
    rev=$(row 20-pre-conflict | jq -r .revision)
    "${entry[@]}" vault set-work-item-estimate --id "$id" --revision "$rev" --minutes 38 > "$out/20-external.log"
    cp "$file" "$out/20-external.md"
    keys Enter
    frame 21-conflict 'Conflict · draft retained'
    frame 21-retained '应保留的冲突草稿'
    cmp "$file" "$out/20-external.md"
    keys Escape
    frame 22-back "> ● [N] $personal"

    keys Space c p
    text "$project"
    keys Enter Enter Enter
    frame 23-project 'Project saved'
    keys Space u p
    frame 24-projects '▶[2] Tree'
    frame 24-empty "> · $project"
    keys f
    frame 25-scope "Scoped to Project · $project"
    capture 26-parent "$parent"
    query 26-parent "$parent"
    parent_id=$(row 26-parent | jq -r .id)
    project_id=$(row 26-parent | jq -er .project_id)
    keys p
    frame 26-property-open 'Title (1/7)'
    keys Tab Delete
    text urgent
    keys Enter
    frame 26-priority 'properties saved'
    frame 26-parent-title "[U] $parent"
    capture 27-child "$child"
    query 27-child "$child"
    child_id=$(row 27-child | jq -r .id)
    row 27-child | jq -e --arg parent "$parent_id" --arg project "$project_id" '.parent_id == $parent and .project_id == $project'
    keys p
    frame 27-property-open 'Title (1/7)'
    keys Tab Delete
    text high
    keys Enter
    frame 27-priority 'properties saved'
    frame 27-child-title "[H] $child"
    capture 28-leaf "$leaf"
    query 28-leaf "$leaf"
    leaf_id=$(row 28-leaf | jq -r .id)
    row 28-leaf | jq -e --arg child "$child_id" --arg project "$project_id" '.parent_id == $child and .project_id == $project'
    prompt "work-item add-dependency $parent_id"
    frame 29-dependency 'prerequisite added'
    frame 29-blocked "! $leaf"
    keys Enter
    frame 30-inspector-title "Title: $leaf"
    frame 30-inspector-id "${leaf_id:0:23}"
    frame 30-inspector-block 'Readiness: blocked'
    keys Escape
    frame 31-tree-back '▶[2] Tree'
    keys p Tab Tab Tab Tab Tab
    frame 32-start 'Plan start (6/7)'
    text '2026-11-30T09:30:00+08:00'
    keys Tab
    text '2026-11-30T10:00:00+08:00'
    keys Enter
    frame 33-plan 'properties saved'
    query 33-leaf "$leaf"
    row 33-leaf | jq -e --arg uuid "$leaf_id" '.id == $uuid and .planned_start == "2026-11-30T09:30:00+08:00" and .planned_end == "2026-11-30T10:00:00+08:00"'

    # Different selections in Tree, Board, and List, including a card following a move.
    keys 3 Home
    frame 34-board '▶[3] Board'
    keys Enter
    frame 35-card "Title: $parent"
    keys Escape
    frame 35-board-return '▶[3] Board'
    keys ']'
    frame 36-moved 'WorkItem · in_progress'
    keys Enter
    frame 37-card-return "Title: $parent"
    frame 37-card-id "${parent_id:0:23}"
    keys Escape
    frame 37-board-back '▶[3] Board'
    keys 1 Down
    frame 38-list '▶[1] List'
    keys Enter
    frame 39-list-id "${child_id:0:23}"
    keys Escape
    frame 39-list-back '▶[1] List'
    keys 2 Enter
    frame 40-tree-restore "Title: $leaf"
    "${pty[@]}" resize-window -t pane -x 28 -y 6
    frame 41-narrow "Title: $leaf"
    frame 41-narrow-hint 'Esc back'
    [[ $(wc -l < "$out/41-narrow.screen") == 6 ]]
    keys Escape
    frame 42-narrow-tree '▶ Tree'
    keys 3
    frame 43-narrow-board 'Board'
    keys 1
    frame 44-narrow-list 'List'
    "${pty[@]}" resize-window -t pane -x 110 -y 52
    frame 45-wide '▶[1] List'
    keys Enter
    frame 46-wide-list-id "${child_id:0:23}"
    keys Escape
    frame 46-list-back '▶[1] List'
    keys 2 Enter
    frame 47-wide-tree-id "${leaf_id:0:23}"
    keys Escape
    frame 47-tree-back '▶[2] Tree'

    prompt 'saved-view create experiment 实验 | {"version":1,"filter":{"op":"status","value":"in_progress"},"limit":20}'
    frame 48-saved-definition 'Saved view experiment'
    keys Escape
    frame 48-return '▶[2] Tree'
    keys s End Enter
    frame 49-view 'experiment'
    keys 1
    frame 49-filtered 'List · 实验 [experiment] (1)'
    rg -qF "$parent" "$out/49-filtered.screen"
    for excluded in "$personal" "$child" "$leaf"; do
        if rg -qF "$excluded" "$out/49-filtered.screen"; then
            printf 'Unexpected row in Saved View: %s\n' "$excluded" >&2
            return 1
        fi
    done
    pending_query

    # Grow the same project beyond the visible Tree viewport using the
    # supported local write path, even when the TUI reads through the Daemon.
    for index in {01..46}; do
        local priority=normal
        if [[ $index == 46 ]]; then priority=low; fi
        "${entry[@]}" vault create-work-item --title "测量 $index" --parent "$leaf_id" --priority "$priority" >> "$out/project-seed.log"
    done
    keys s Home Enter 2
    frame 49-large 'all (50)'
    keys End Up Up
    frame 49-scrolled '>         ○ 测量 46'
    "${pty[@]}" resize-window -t pane -x 28 -y 6
    frame 49-small '>         ○ 测量 46'
    "${pty[@]}" resize-window -t pane -x 110 -y 52
    # Wait for the wide footer so the lower rows have finished drawing.
    frame 49-restored 'c complete · p edit · n capture · s views · F5 palette · u undo'
    rg -qF '>         ○ 测量 46' "$out/49-restored.screen"
    diff -u <(rg -o '测量 [0-9]+' "$out/49-scrolled.screen") \
        <(rg -o '测量 [0-9]+' "$out/49-restored.screen")
    keys Space u s
    frame 50-switch-tasks "> ● [N] $personal"
    keys Escape
    frame 51-return-home Month
    "${entry[@]}" validate > "$out/validate.log"
    printf 'validate\t0\n' >> "$out/exits.tsv"
    [[ ! -e $out/editor-invoked ]]
    stop
}

color_sgr='\x1b\[([0-9]+;)*(3[0-8]|4[0-8]|9[0-7]|10[0-7])(;[0-9]+)*m'
for spec in 'local default color' 'local high-contrast color' 'local high-contrast mono' \
            'daemon default color' 'daemon high-contrast color' 'daemon high-contrast mono'; do
    read -r mode theme color <<< "$spec"
    printf 'Running %s %s %s\n' "$mode" "$theme" "$color"
    start "$mode" "$theme" "$color"
    walk
    if [[ $color == mono ]]; then
        if rg -q "$color_sgr" "$out/41-narrow.ansi"; then
            printf 'Unexpected color in monochrome Inspector\n' >&2
            exit 1
        fi
    else
        rg -q "$color_sgr" "$out/41-narrow.ansi"
    fi
done
