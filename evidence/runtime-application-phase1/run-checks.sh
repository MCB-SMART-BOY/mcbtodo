#!/usr/bin/env bash
set -uo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
evidence="$repo/evidence/runtime-application-phase1"
archive=${MCBTODO_PHASE1_LOG_DIR:-"$evidence"}
cd "$repo" || exit 1
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=3 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_TERM_COLOR=never
unset DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_RUNTIME_DIR
candidate=857c7993e28795c1f5d449c624d68e070dcc7355
if [[ $(git rev-parse HEAD) != "$candidate" ]] || ! git diff --quiet HEAD --; then
    printf 'Expected unchanged tracked files from %s\n' "$candidate" >&2
    exit 2
fi
mkdir -p "$archive/logs" target/phase1-baseline-src || exit $?
if [[ ! -e "$archive/exit-codes.tsv" ]]; then
    printf 'check\texit\n' > "$archive/exit-codes.tsv" || exit $?
fi
failed=0
record() {
    local name=$1 status
    shift
    if [[ -e "$archive/logs/$name.log" ]]; then
        printf 'Will not overwrite %s. Set MCBTODO_PHASE1_LOG_DIR to a fresh directory.\n' "$archive/logs/$name.log" >&2
        failed=2
        return 2
    fi
    {
        printf "command:"
        printf " %q" "$@"
        printf "\n"
        "$@"
        status=$?
        printf "exit=%s\n" "$status"
        printf "%s\t%s\n" "$name" "$status" >> "$archive/exit-codes.tsv"
    } > "$archive/logs/$name.log" 2>&1
    if (( status != 0 )); then
        failed=$status
    fi
    return "$status"
}
case ${1:-} in
    audit)
        record ancestry bash -e -o pipefail -c '
            date --iso-8601=seconds
            uname -sm
            rustc -Vv
            rustup target list --installed
            bwrap --version
            nu --version
            git log -6 --format="%H %P %s"
            git merge-base --is-ancestor 5c516482dde1f196ae536baa1ebad365e84badde 9c04995fb905c780e35571b5bec3f61ce3330d07
            git merge-base --is-ancestor 9c04995fb905c780e35571b5bec3f61ce3330d07 857c7993e28795c1f5d449c624d68e070dcc7355
            git rev-parse main origin/main
            git diff --name-status 1007944..HEAD
            git diff --exit-code 1007944..HEAD -- crates/application crates/workflow crates/protocol apps/mcbtodo apps/mcbtodo-worker crates/client crates/tui Cargo.lock
            git diff --exit-code a429008..HEAD -- crates/protocol
            git status --porcelain --untracked-files=all --ignored -- examples/vault tests/fixtures/vault tests/fixtures/workflow-history
            git diff --check a429008..HEAD
        '
        record fixture bash -e -o pipefail -c '
            sha256sum tests/fixtures/workflow-history/{graph.yaml,observed.json,artifact.txt,8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9.json}
            jq "{waiting,succeeded,steps,completion,proposal}" tests/fixtures/workflow-history/observed.json
        '
        ;;
    native)
        record workspace env MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check
        record example cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
        record candidate-build cargo build --locked --workspace --bin mcbtodo --bin mcbtodo-daemon --bin mcbtodo-worker || exit $?
        record package cargo xtask package --bin-dir target/debug --out-dir target/phase1-package || exit $?
        record extract bash -o pipefail -c 'mkdir -p target/phase1-package/extracted && sha256sum target/phase1-package/mcbtodo-linux-aarch64.tar.gz && tar -xzf target/phase1-package/mcbtodo-linux-aarch64.tar.gz -C target/phase1-package/extracted && file target/phase1-package/extracted/usr/bin/mcbtodo* && sha256sum target/phase1-package/extracted/usr/bin/mcbtodo*' || exit $?
        record fixed-sandbox cargo xtask smoke --bin-dir target/phase1-package/extracted/usr/bin --sandbox
        record vault-journey cargo xtask smoke-vault-journey --bin-dir target/phase1-package/extracted/usr/bin
        ;;
    baseline)
        record baseline-export bash -o pipefail -c 'git archive a429008d03c11e425aaf3b9b6039a5a93baa5244 | tar -xf - -C target/phase1-baseline-src' || exit $?
        record baseline-build env CARGO_BUILD_JOBS=2 cargo build --locked --manifest-path target/phase1-baseline-src/Cargo.toml -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker || exit $?
        record baseline-binaries sha256sum target/phase1-baseline-src/target/debug/{mcbtodo,mcbtodo-daemon,mcbtodo-worker}
        ;;
    history)
        record historical-upgrade cargo xtask smoke-workflow-history --bin-dir target/phase1-package/extracted/usr/bin --baseline-bin-dir target/phase1-baseline-src/target/debug
        ;;
    release)
        record release-build cargo build --release --locked --workspace --bin mcbtodo --bin mcbtodo-daemon --bin mcbtodo-worker || exit $?
        record release-package cargo xtask package --out-dir target/phase1-release || exit $?
        record release-extract bash -e -o pipefail -c '
            mkdir -p target/phase1-release/extracted
            sha256sum target/phase1-release/mcbtodo-linux-aarch64.tar.gz
            tar -xzf target/phase1-release/mcbtodo-linux-aarch64.tar.gz -C target/phase1-release/extracted
            cmp apps/mcbtodo-daemon/assets/mcbtodo-daemon.service target/phase1-release/extracted/usr/lib/systemd/user/mcbtodo-daemon.service
            cmp LICENSE target/phase1-release/extracted/usr/share/licenses/mcbtodo/LICENSE
            file target/phase1-release/extracted/usr/bin/mcbtodo*
            sha256sum target/phase1-release/extracted/usr/bin/mcbtodo*
        ' || exit $?
        record release-sandbox cargo xtask smoke --bin-dir target/phase1-release/extracted/usr/bin --sandbox
        ;;
    reminder)
        record reminder-crash uv run --offline --no-project "$evidence/reminder-crash.py" target/phase1-package/extracted/usr/bin
        ;;
    cross)
        export CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR="$repo/target/phase1-cross"
        for target in aarch64-apple-darwin x86_64-pc-windows-msvc x86_64-unknown-linux-gnu; do
            record "$target" env RUSTFLAGS="-D warnings" cargo check --locked --tests --target "$target" -p mcbtodo-domain -p mcbtodo-ports -p mcbtodo-agent-codex -p mcbtodo-plugin -p mcbtodo-platform -p mcbtodo-protocol -p mcbtodo-execution -p mcbtodo-worker -p mcbtodo-xtask
        done
        ;;
    *) printf "Usage: %s audit|native|baseline|history|release|reminder|cross\n" "$0" >&2; exit 2 ;;
esac
exit "$failed"
