#!/usr/bin/env bash
set -euo pipefail

script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
candidate=${1:?pass the full candidate commit SHA}
baseline_bin_dir=$(realpath "${2:?pass the Workflow Application baseline bin directory}")
cd -- "$script_dir/../.."

if [[ $(git rev-parse HEAD) != "$candidate" || -n $(git status --porcelain) ]]; then
    printf 'Expected a clean worktree at %s\n' "$candidate" >&2
    exit 1
fi
for binary in mcbtodo mcbtodo-daemon mcbtodo-worker; do
    test -x "$baseline_bin_dir/$binary"
done

unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_RUNTIME_DIR
export CARGO_NET_OFFLINE=true CARGO_TERM_COLOR=never
mkdir -p target
run_dir=$(mktemp -d "$PWD/target/proposal-application-checks.XXXXXX")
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

record platform bash -ec 'date -Iseconds; git rev-parse HEAD main origin/main; uname -sm; rustc -V; bwrap --version; nu --version; jq --version'
record build cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
if (( failed != 0 )); then exit 1; fi

bin_dir="$run_dir/bin"
mkdir "$bin_dir" "$run_dir/example-home"
for binary in mcbtodo mcbtodo-daemon mcbtodo-worker; do
    cp "target/debug/$binary" "$bin_dir/$binary"
done

record binaries bash -ec 'file "$@"; sha256sum "$@"' _ \
    "$bin_dir"/mcbtodo{,-daemon,-worker} "$baseline_bin_dir"/mcbtodo{,-daemon,-worker}
record workspace env MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check
record agent cargo xtask agent validate
record example env HOME="$run_dir/example-home" "$bin_dir/mcbtodo" \
    --vault examples/vault --timezone Asia/Shanghai validate
record fault cargo test --locked -p mcbtodo-client --lib proposal::tests
record backup cargo test --locked -p mcbtodo --bin mcbtodo backup::tests::
record inbox cargo xtask smoke-vault-journey --bin-dir "$bin_dir" --baseline-bin-dir "$baseline_bin_dir"
record sandbox cargo xtask smoke --bin-dir "$bin_dir" --sandbox
record refs bash -ec 'git rev-parse HEAD main origin/main; git diff --check; test -z "$(git status --porcelain)"'
exit "$failed"
