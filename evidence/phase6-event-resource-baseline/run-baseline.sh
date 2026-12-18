#!/usr/bin/env bash
set -euo pipefail

baseline=857c7993e28795c1f5d449c624d68e070dcc7355
evidence_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
cd -- "$evidence_dir/../.."

if [[ $(git rev-parse HEAD) != "$baseline" ]] || ! git diff --quiet "$baseline" --; then
    printf 'Expected baseline %s with no build-input edits.\n' "$baseline" >&2
    exit 2
fi

export CARGO_BUILD_JOBS=2 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_TERM_COLOR=never
export CARGO_TARGET_DIR="$PWD/target"
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_RUNTIME_DIR
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export TMPDIR="$scratch"

output=$(mktemp -d "$evidence_dir/run-$(date +%Y%m%dT%H%M%S)-XXXXXX")
printf 'Evidence: %s\n' "$output"
mkdir -- "$output/logs"
{
    date -Iseconds
    git rev-parse HEAD
    rustc --version
    cargo --version
    uname -sm
    printf 'CARGO_BUILD_JOBS=%s CARGO_PROFILE_DEV_DEBUG=%s CARGO_PROFILE_TEST_DEBUG=%s\n' \
        "$CARGO_BUILD_JOBS" "$CARGO_PROFILE_DEV_DEBUG" "$CARGO_PROFILE_TEST_DEBUG"
} > "$output/environment.txt"
printf 'id\texit\tpasses\tcommand\n' > "$output/exit-codes.tsv"

failed=0
run() {
    local id=$1 expected_passes=$2
    shift 2
    local log="$output/logs/$id.log" status=0 passed command
    "$@" > "$log" 2>&1 || status=$?
    passed=$(awk '/^test result:/ {total += $4} END {print total + 0}' "$log")
    printf -v command '%q ' "$@"
    printf '%s\t%s\t%s\t%s\n' "$id" "$status" "$passed" "${command% }" >> "$output/exit-codes.tsv"
    printf '%s exit=%s passes=%s\n' "$id" "$status" "$passed"
    if (( status != 0 || passed != expected_passes )); then
        failed=1
    fi
}

daemon=(cargo test --offline --locked -p mcbtodo-daemon --bin mcbtodo-daemon)
sqlite=(cargo test --offline --locked -p mcbtodo-storage-sqlite --lib)
vault=(cargo test --offline --locked -p mcbtodo-vault --lib)
cli=(cargo test --offline --locked -p mcbtodo --test cli)

run worker-build 0 cargo build --offline --locked -p mcbtodo-worker --bin mcbtodo-worker
run event-triggers 10 "${daemon[@]}" runtime::completion_trigger_tests:: -- --test-threads=1
run event-poll-retry 1 "${daemon[@]}" runtime::completion_poller::tests::delivery_failure_retries_from_the_durable_cursor -- --exact
run scheduler 3 "${daemon[@]}" runtime::scheduler_tests:: -- --test-threads=1
run approval 1 "${daemon[@]}" runtime::tests::approval_survives_restart_and_rejection_produces_a_report -- --exact
run stuck-worker 1 "${daemon[@]}" runtime::tests::script_worker_that_ignores_cancel_loses_its_execution_slot_without_replay -- --exact
run deadline-fence 1 "${daemon[@]}" runtime::tests::expired_script_result_is_fenced_at_commit -- --exact
run result-rollback 1 "${daemon[@]}" runtime::tests::result_commit_failure_becomes_unknown_without_replay_after_restart -- --exact
run agent-budget 14 "${daemon[@]}" runtime::agent_budget_tests:: -- --test-threads=1
run sqlite-full-binding 1 "${sqlite[@]}" worker_attempts_are_started_once_and_fenced_by_their_full_binding
run sqlite-restart-epoch 1 "${sqlite[@]}" worker_attempt_epochs_increase_and_restart_invalidates_uncertain_work
run sqlite-clock-rollback 1 "${sqlite[@]}" clock_delivery_rolls_back_a_partial_batch_and_retries_after_restart
run vault-page 2 "${vault[@]}" persistence::tests::completion_page
run vault-reconcile 3 "${vault[@]}" persistence::tests::recovery_
run vault-hot-journal 1 "${vault[@]}" persistence::tests::completion_snapshot_recovers_a_hot_journal_on_a_disposable_copy
run vault-v1 1 "${vault[@]}" persistence::tests::version_one_pending_completion_migrates_without_assigning_an_origin
run vault-v2 1 "${vault[@]}" persistence::tests::version_two_journal_retains_origin_and_workflow_delivery
run cli-export 1 "${cli[@]}" vault_commands_create_and_schedule_work_with_dependency_checks -- --exact
run cli-import 1 "${cli[@]}" logical_completion_import_retries_a_partial_file_and_preserves_identity -- --exact

exit "$failed"
