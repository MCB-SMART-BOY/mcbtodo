#!/usr/bin/env bash
# Run from any directory. Requires Linux, Cargo, uv, jq, and standard system tools.
set -euo pipefail
umask 077
bench_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
cd "$bench_dir/../.."
out=$(realpath -m -- "${1:?usage: run.sh NEW_OUTPUT_DIRECTORY}")
mode=${2:-both}
case "$mode" in both|pty|render) ;; *) printf 'Expected both, pty or render\n' >&2; exit 2 ;; esac
mkdir -- "$out"
scratch=$(mktemp -d /var/tmp/mcbtodo-tui.XXXXXXXX)
daemon_pid=
cleanup() {
    if [[ -n $daemon_pid ]]; then
        kill "$daemon_pid" 2>/dev/null || true
        wait "$daemon_pid" 2>/dev/null || true
    fi
    rm -rf -- "$scratch"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

toolchain=${TOOLCHAIN:-1.100.0}
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$scratch/target"}
export MCBTODO_BENCH_DAEMON_HOME="$scratch/daemon"
export MCBTODO_BENCH_RELAY_HOME="$scratch/relay"
export MCBTODO_BENCH_PTY_REPS=${MCBTODO_BENCH_PTY_REPS:-20}
export MCBTODO_BENCH_SESSIONS=${MCBTODO_BENCH_SESSIONS:-2}
export MCBTODO_BENCH_RENDER_REPS=${MCBTODO_BENCH_RENDER_REPS:-100}
export MCBTODO_BENCH_BIN="$CARGO_TARGET_DIR/release"
export MCBTODO_BENCH_PTY_LOG="$out/pty.jsonl"
export MCBTODO_BENCH_RENDER_LOG="$out/render.jsonl"
export MCBTODO_BENCH_EXTRA_LOG="$out/extra.jsonl"
bin="$MCBTODO_BENCH_BIN"
vault="$MCBTODO_BENCH_DAEMON_HOME/.mcbtodo/vault"
mkdir -p "$MCBTODO_BENCH_DAEMON_HOME"/.mcbtodo "$MCBTODO_BENCH_RELAY_HOME"

exec 3>"$out/commands.log"
export BASH_XTRACEFD=3
set -x
{
    date -Is
    git rev-parse HEAD
    git status --short
    git diff --stat
    sha256sum benchmarks/tui-latency/{run.sh,generate.py,summary.jq} \
        crates/tui/src/tui/latency_bench.rs xtask/src/smoke/latency.rs Cargo.lock
    rustc "+$toolchain" -vV
    cargo "+$toolchain" -V
    uv --version
    uname -srm
    lscpu
    rg 'MemTotal|MemAvailable' /proc/meminfo
    rg 'Cpus_allowed_list' /proc/self/status
    findmnt -T "$scratch" -no FSTYPE,OPTIONS
    cat /proc/loadavg /proc/pressure/{cpu,io,memory}
} > "$out/environment.txt"

cargo "+$toolchain" build --locked --release -p mcbtodo -p mcbtodo-daemon -j 4 \
    >"$out/build.log" 2>&1
if [[ $mode != pty ]]; then
    cargo "+$toolchain" test --locked --release -p mcbtodo-tui --lib --no-run -j 4 \
        >"$out/render-build.log" 2>&1
fi
if [[ $mode != render ]]; then
    cargo "+$toolchain" test --locked --release -p mcbtodo-xtask --bin xtask --no-run -j 4 \
        >"$out/pty-build.log" 2>&1
fi
sha256sum "$bin"/mcbtodo{,-daemon} >"$out/binaries.sha256"
uv run --no-project "$bench_dir/generate.py" "$vault" "$scratch/fixture" >"$out/generate.log"
cp -- "$scratch/fixture/fixture.json" "$out/fixture.json"
sha256sum "$scratch/fixture"/{vault.sha256,expected-outline.txt} >"$out/fixture.sha256"
cli=(env -i "HOME=$MCBTODO_BENCH_DAEMON_HOME" LANG=C.UTF-8 TZ=Asia/Shanghai "$bin/mcbtodo")
relay_cli=(env -i "HOME=$MCBTODO_BENCH_RELAY_HOME" LANG=C.UTF-8 TZ=Asia/Shanghai "$bin/mcbtodo")
"${cli[@]}" init
"${relay_cli[@]}" init
for bench_home in "$MCBTODO_BENCH_DAEMON_HOME" "$MCBTODO_BENCH_RELAY_HOME"; do
    printf 'timezone = "Asia/Shanghai"\nhome_view = "restore_last_view"\n' \
        >"$bench_home/.config/mcbtodo/config.toml"
    printf 'outline' >"$bench_home/.mcbtodo/state/last-view"
done
"${cli[@]}" --timezone Asia/Shanghai validate >"$out/validate.log"
env -i "HOME=$MCBTODO_BENCH_DAEMON_HOME" LANG=C.UTF-8 TZ=Asia/Shanghai \
    "$bin/mcbtodo-daemon" >"$out/daemon.log" 2>&1 &
daemon_pid=$!
for ((attempt=0; attempt<100; attempt++)); do
    kill -0 "$daemon_pid"
    if "${cli[@]}" timer status >"$out/daemon-ready.log" 2>&1; then
        break
    fi
    sleep .05
done
[[ $attempt -lt 100 ]]
"${cli[@]}" --timezone Asia/Shanghai outline --daemon >"$scratch/actual-outline.txt"
cmp "$scratch/actual-outline.txt" "$scratch/fixture/expected-outline.txt"
{
    wc -l "$scratch/actual-outline.txt"
    rg -c '^  Phase 0 Task [0-9]{5}$' "$scratch/actual-outline.txt"
    sha256sum "$scratch/actual-outline.txt"
} >"$out/outline-verified.txt"

date -Is >"$out/sampling-start.txt"
cat /proc/loadavg /proc/pressure/{cpu,io,memory} >>"$out/sampling-start.txt"
rg '^Vm(HWM|RSS):' "/proc/$daemon_pid/status" >"$out/daemon-memory-before.txt"
logs=()
if [[ $mode != render ]]; then
    cargo "+$toolchain" test --locked --release -p mcbtodo-xtask --bin xtask \
        smoke::latency::release_pty_latency -- --exact --ignored --nocapture \
        >"$out/pty.log" 2>&1
    logs+=("$out/pty.jsonl")
fi
if [[ $mode != pty ]]; then
    cargo "+$toolchain" test --locked --release -p mcbtodo-tui --lib \
        tui::latency_bench::release_cached_redraw -- --exact --ignored --nocapture \
        >"$out/render.log" 2>&1
    logs+=("$out/render.jsonl")
fi
date -Is >"$out/sampling-end.txt"
cat /proc/loadavg /proc/pressure/{cpu,io,memory} >>"$out/sampling-end.txt"
rg '^Vm(HWM|RSS):' "/proc/$daemon_pid/status" >"$out/daemon-memory-after.txt"
(cd "$vault" && sha256sum --quiet --check "$scratch/fixture/vault.sha256")
printf 'All 33,465 fixture Markdown digests still match.\n' >"$out/vault-verified.txt"
jq -s -f "$bench_dir/summary.jq" "${logs[@]}" >"$out/summary.json"
