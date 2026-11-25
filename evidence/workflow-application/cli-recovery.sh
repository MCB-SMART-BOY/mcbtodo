#!/usr/bin/env bash
set -euo pipefail

bin_dir=$(realpath "${1:?pass the candidate bin directory}")
test -x "$bin_dir/mcbtodo"
test -x "$bin_dir/mcbtodo-daemon"
test -x "$bin_dir/mcbtodo-worker"
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_RUNTIME_DIR

temp=$(mktemp -d /tmp/mcbtodo-cli-recovery.XXXXXX)
fixture_home="$temp/home"
daemon_pid=
cleanup() {
    local status=$?
    if [[ -n "$daemon_pid" ]]; then
        kill "$daemon_pid" 2>/dev/null || true
        wait "$daemon_pid" 2>/dev/null || true
    fi
    if (( status != 0 )) && [[ -f "$temp/daemon.log" ]]; then
        cat "$temp/daemon.log" >&2
    fi
    rm -rf -- "$temp"
}
trap cleanup EXIT
mkdir -m 700 "$fixture_home"
cli() { env HOME="$fixture_home" "$bin_dir/mcbtodo" "$@"; }
cli init
cp -R tests/fixtures/vault/. "$fixture_home/.mcbtodo/vault"

start_daemon() {
    local i
    env HOME="$fixture_home" "$bin_dir/mcbtodo-daemon" >>"$temp/daemon.log" 2>&1 &
    daemon_pid=$!
    for ((i=0; i<100; ++i)); do
        kill -0 "$daemon_pid"
        if cli timer status >/dev/null 2>&1; then return 0; fi
        sleep 0.1
    done
    return 1
}

await_run() {
    local run_id=$1 state=$2 run i
    for ((i=0; i<100; ++i)); do
        run=$(cli workflow inspect "$run_id")
        if jq -e --arg state "$state" '.state == $state' <<<"$run" >/dev/null; then
            printf '%s\n' "$run"
            return 0
        fi
        sleep 0.1
    done
    printf 'Timed out waiting for %s: %s\n' "$state" "$run" >&2
    return 1
}

printf '%s\n' 'schema: mcbtodo.workflow/v1' 'id: cli-recovery' \
    'name: CLI recovery' 'entry: test' 'nodes:' \
    '  test: {kind: script, runner: bash, source: slow.sh, timeout_seconds: 30, capabilities: []}' \
    >"$temp/graph.yaml"
printf '%s\n' '(printf "{}" > "$PROD_OUTPUT_JSON"; kill -STOP "$BASHPID") &' \
    'wait' >"$temp/slow.sh"

start_daemon
revision=$(cli workflow publish "$temp/graph.yaml")
cli workflow authorize-script "$revision" test | jq -e '.granted == true'
run_id=$(cli workflow run "$revision" | jq -er '.id')
await_run "$run_id" running

# Wait for the test script to write inside its sandbox before interrupting.
marker=
for ((i=0; i<100; ++i)); do
    for output in "$fixture_home/.mcbtodo/state"/script-sandbox-*/output.json; do
        if [[ -f "$output" && $(cat "$output") == '{}' ]]; then marker=$output; break; fi
    done
    if [[ -n "$marker" ]]; then break; fi
    sleep 0.1
done
if [[ -z "$marker" ]]; then
    cli workflow inspect "$run_id" >&2
    printf 'Timed out waiting for the sandbox marker\n' >&2
    exit 1
fi
kill -KILL "$daemon_pid"
status=0
wait "$daemon_pid" || status=$?
daemon_pid=
printf 'Interrupted test daemon exit=%s\n' "$status"
test "$status" -eq 137

start_daemon
await_run "$run_id" outcome_unknown
cli workflow resolve "$run_id" --outcome completed --note 'Sandbox output observed' |
    jq -e '.outcome == "completed" and .note == "Sandbox output observed"'
status=0
cli workflow resolve "$run_id" --outcome failed --note 'Conflict probe' \
    >"$temp/duplicate.log" 2>&1 || status=$?
cat "$temp/duplicate.log"
printf 'Duplicate resolve exit=%s\n' "$status"
test "$status" -eq 1
rg -F 'already has an operator resolution' "$temp/duplicate.log"
cli workflow inspect "$run_id" | jq -e \
    '.state == "outcome_unknown" and .step_count == 0 and .resolution.outcome == "completed"'

cli workflow revoke-script "$revision" test | jq -e '.granted == false'
refused_id=$(cli workflow run "$revision" | jq -er '.id')
await_run "$refused_id" failed | jq -e '.detail | contains("authorization")'
