#!/usr/bin/env bash
set -euo pipefail

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
baseline_bin_dir=$(realpath "${1:?pass the Phase 1 baseline bin directory}")
cd -- "$script_dir/../.."

candidate=b612c6ad9e6980481889d3b6d3ab0dcfc078d5da
if [[ $(git rev-parse HEAD) != "$candidate" ]] ||
    ! git diff --quiet "$candidate" -- Cargo.toml Cargo.lock apps crates tests xtask; then
    printf 'Expected the clean source snapshot %s\n' "$candidate" >&2
    exit 1
fi
for binary in mcbtodo mcbtodo-daemon mcbtodo-worker; do
    test -x "$baseline_bin_dir/$binary"
done

unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_RUNTIME_DIR
export CARGO_NET_OFFLINE=true CARGO_TERM_COLOR=never
mkdir -p target
run_dir=$(mktemp -d "$PWD/target/workflow-application-checks.XXXXXX")
printf '%s\n' "$run_dir"
failed=0

record() {
    local name=$1 status=0
    shift
    {
        printf 'command:'
        printf ' %q' "$@"
        printf '\n'
        "$@" || status=$?
        printf 'exit=%s\n' "$status"
    } >"$run_dir/$name.log" 2>&1
    printf '%s\t%s\n' "$name" "$status" | tee -a "$run_dir/exit-codes.tsv"
    if (( status != 0 )); then failed=1; fi
}

record platform bash -c 'set -e; git rev-parse HEAD main origin/main; uname -sm; rustc -V; bwrap --version; nu --version; tmux -V'
record build cargo build --locked --workspace
if (( failed != 0 )); then exit 1; fi
bin_dir="$run_dir/bin"
mkdir "$bin_dir"
for binary in mcbtodo mcbtodo-daemon mcbtodo-worker; do
    cp "target/debug/$binary" "$bin_dir/$binary"
done

record binaries bash -c 'set -e; file "$@"; sha256sum "$@"' _ \
    "$bin_dir"/mcbtodo{,-daemon,-worker} "$baseline_bin_dir"/mcbtodo{,-daemon,-worker}
record contract cargo test --locked -p mcbtodo-daemon workflow_command_contract_is_shared_by_application_and_legacy_ipc
record fencing cargo test --locked --workspace worker_attempt
record workspace env MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check
record example cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
record sandbox cargo xtask smoke --bin-dir "$bin_dir" --sandbox
record historical cargo xtask smoke-workflow-history --bin-dir "$bin_dir" --baseline-bin-dir "$baseline_bin_dir"
record vault cargo xtask smoke-vault-journey --bin-dir "$bin_dir"
record cli-recovery bash "$script_dir/cli-recovery.sh" "$bin_dir"
exit "$failed"
