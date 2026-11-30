#!/usr/bin/env bash
# Offline Linux installation acceptance. Product source is always read from Git.
set -Eeuo pipefail
umask 077
export LC_ALL=C

readonly phase0=a429008d03c11e425aaf3b9b6039a5a93baa5244
readonly baseline=8518291289b79f4d3c6bf3c532b9f57cc331598a
readonly work_unit=30000000-0000-4000-8000-000000000002
readonly workflow_run=77000000-0000-4000-8000-000000000067
bins=(mcbtodo mcbtodo-daemon mcbtodo-worker)

log_command() {
    printf '+'
    printf ' %q' "$@"
    printf '\n'
}

run() {
    log_command "$@"
    local status=0
    "$@" || status=$?
    printf 'exit=%d\n' "$status"
    return "$status"
}

expect() {
    local expected=$1 status=0
    shift
    run "$@" || status=$?
    if [[ $status != "$expected" ]]; then
        printf 'Expected exit=%d, got exit=%d\n' "$expected" "$status" >&2
        return 1
    fi
}

cargo_in() {
    local source=$1
    shift
    (cd "$source" && run env CARGO_TARGET_DIR="$source/target" cargo "$@")
}

extract_source() {
    local sha=$1 destination=$2
    mkdir "$destination"
    printf '+ git archive --format=tar %s | tar -xf - -C %q\n' "$sha" "$destination"
    git archive --format=tar "$sha" | tar -xf - -C "$destination"
    printf 'git archive and tar exit=0\n'
}

build_release() {
    local source=$1 destination=$2
    cargo_in "$source" build --offline --locked --release --workspace \
        --bin mcbtodo --bin mcbtodo-daemon --bin mcbtodo-worker &&
        cargo_in "$source" xtask package --bin-dir "$source/target/release" \
            --out-dir "$destination" &&
        (cd "$destination" && run bash -o pipefail -c \
            'sha256sum "$1" | tee "$1.sha256"' checksum "mcbtodo-linux-$arch.tar.gz") &&
        (cd "$source/target/release" &&
            capture "$destination/binaries.sha256" sha256sum "${bins[@]}")
}

stop_daemon() {
    if [[ -n ${daemon_pid:-} ]]; then
        run kill -TERM "$daemon_pid" || true
        local status=0
        wait "$daemon_pid" || status=$?
        printf 'wait daemon_pid=%s exit=%d\n' "$daemon_pid" "$status"
        daemon_pid=
        [[ $status == 0 || $status == 143 ]]
    fi
}

start_daemon() {
    local attempt
    log_command mcbtodo-daemon
    mcbtodo-daemon &
    daemon_pid=$!
    local socket="$HOME/.mcbtodo/state/mcbtodo-daemon.sock"
    for ((attempt=0; attempt<100; attempt++)); do
        kill -0 "$daemon_pid" || return 1
        if [[ -S $socket ]] && timeout 1s mcbtodo timer status --json \
            >"$TMPDIR/daemon-ready" 2>&1; then
            run stat -c '%F %a %n' "$socket"
            run timeout 5s mcbtodo timer status --json
            return
        fi
        sleep 0.1
    done
    printf 'Foreground Daemon did not bind %s\n' "$socket" >&2
    if [[ -f $TMPDIR/daemon-ready ]]; then
        run cat "$TMPDIR/daemon-ready"
    fi
    return 1
}

capture() {
    local destination=$1 status=0
    shift
    log_command "$@"
    "$@" >"$destination" || status=$?
    cat "$destination"
    printf 'exit=%d\n' "$status"
    return "$status"
}

cargo_install() {
    local source=$1 prefix=$2 bin
    shift 2
    for bin in "${bins[@]}"; do
        cargo_in "$source" install --offline --locked --root "$prefix" --path "apps/$bin" "$@"
    done
}

verify_path() {
    local prefix=$1 bin registration
    hash -r
    for bin in "${bins[@]}"; do
        run command -v "$bin"
        run test "$(command -v "$bin")" = "$prefix/bin/$bin"
        run test -x "$prefix/bin/$bin"
        run sha256sum "$prefix/bin/$bin"
    done
    registration=$(run cargo install --list --root "$prefix")
    printf '%s\n' "$registration"
    run diff -u <(printf '%s\n' "${bins[@]}" | sort) \
        <(printf '%s\n' "$registration" | sed -n 's/^    //p' | sort)
    run diff -u <(printf '%s\n' "${bins[@]}" | sort) \
        <(find "$prefix/bin" -mindepth 1 -printf '%f\n' | sort)
    run find "$prefix" -mindepth 1 -printf '%y %P\n'
}

data_manifest() {
    local scratch=$1 destination=$2
    (cd "$scratch" || exit
        find home/.config/mcbtodo home/.mcbtodo/vault -type f -print0 |
            sort -z | xargs -0 -r sha256sum || exit
        sha256sum xdg-config/systemd/user/mcbtodo-daemon.service \
            xdg-config/systemd/user/other.service cargo-prefix/keep.txt home/keep.txt
    ) >"$destination"
}

vault_manifest() {
    local vault=$1 destination=$2
    (cd "$vault" && find . -type f -print0 |
        sort -z | xargs -0 -r sha256sum) >"$destination"
}

install_archive() {
    local source=$1 archive=$2 prefix=$3
    local expected actual listing entry
    expected=$(printf '%s\n' usr usr/bin usr/bin/{mcbtodo,mcbtodo-daemon,mcbtodo-worker} \
        usr/lib usr/lib/systemd usr/lib/systemd/user usr/lib/systemd/user/mcbtodo-daemon.service \
        usr/share usr/share/licenses usr/share/licenses/mcbtodo usr/share/licenses/mcbtodo/LICENSE | sort)
    run sha256sum "$archive" || return
    (cd "$(dirname -- "$archive")" && run sha256sum -c "$(basename -- "$archive").sha256") || return
    listing=$(tar -tvzf "$archive") || return
    log_command tar -tvzf "$archive"
    printf '%s\nexit=0\n' "$listing"
    run test -z "$(printf '%s\n' "$listing" | sed -n '/^[^d-]/p')" || return
    actual=$(tar -tzf "$archive" | sed 's:/$::' | sort) || return
    run diff -u <(printf '%s\n' "$expected") <(printf '%s\n' "$actual") || return
    run mkdir "$prefix" || return
    printf 'unowned archive sentinel\n' >"$prefix/keep.txt" || return
    (umask 022; run tar -xzf "$archive" -C "$prefix") || return
    run diff -u <(printf '%s\n' "$expected" keep.txt | sort) \
        <(cd "$prefix" && find . -mindepth 1 -printf '%P\n' | sort) || return
    for entry in "${bins[@]}"; do
        run test "$(stat -c %a "$prefix/usr/bin/$entry")" = 755 || return
        run test -f "$prefix/usr/bin/$entry" || return
        run test ! -L "$prefix/usr/bin/$entry" || return
        run file "$prefix/usr/bin/$entry" || return
        run sha256sum "$prefix/usr/bin/$entry" || return
    done
    (cd "$prefix/usr/bin" && run sha256sum -c "$(dirname -- "$archive")/binaries.sha256") || return
    run cmp "$source/LICENSE" "$prefix/usr/share/licenses/mcbtodo/LICENSE" || return
    run cmp "$source/apps/mcbtodo-daemon/assets/mcbtodo-daemon.service" \
        "$prefix/usr/lib/systemd/user/mcbtodo-daemon.service" || return
    run test "$(stat -c %a "$prefix/usr/share/licenses/mcbtodo/LICENSE")" = 644 || return
    run test "$(stat -c %a "$prefix/usr/lib/systemd/user/mcbtodo-daemon.service")" = 644 || return
    run grep -Fx 'unowned archive sentinel' "$prefix/keep.txt"
}

systemd_isolation_probe() {
    local scratch=$1 status=0 namespaces
    printf '\n=== Isolated systemd user manager prerequisite ===\n'
    namespaces=$(readlink /proc/self/ns/{pid,mnt,user,net})
    log_command readlink /proc/self/ns/{pid,mnt,user,net}
    printf '%s\nexit=0\n' "$namespaces"
    local -a host_ns
    mapfile -t host_ns < <(printf '%s\n' "$namespaces")
    local -a compat=(--symlink usr/bin /bin --symlink usr/lib /lib)
    [[ ! -L /lib64 ]] || compat+=(--symlink "$(readlink /lib64)" /lib64)
    run timeout --kill-after=2s 10s bwrap --unshare-all --die-with-parent --new-session \
        --ro-bind /usr /usr "${compat[@]}" --proc /proc --dev /dev --tmpfs /run \
        --tmpfs /sys --bind "$scratch" /replay --clearenv --setenv PATH /usr/bin:/bin \
        --setenv HOME /replay/home --setenv XDG_RUNTIME_DIR /replay/xdg-run \
        --setenv XDG_CONFIG_HOME /replay/xdg-config \
        --setenv DBUS_SESSION_BUS_ADDRESS unix:path=/replay/xdg-run/bus \
        -- /bin/bash -ec 'set -x
            for ns in pid mnt user net; do
                guest_ns=$(readlink "/proc/self/ns/$ns")
                test "$guest_ns" != "$1"
                shift
            done
            stat -fc %T /run /sys
            test ! -S /run/systemd/private
            test ! -S /run/dbus/system_bus_socket
            test ! -e "$XDG_RUNTIME_DIR/bus"
            exec /usr/lib/systemd/systemd --user' isolated "${host_ns[@]}" || status=$?
    printf 'systemd_manager_probe_exit=%d\n' "$status"
    printf 'PENDING: service enable/start/stop/restart in a separately booted disposable Linux guest\n'
}

check_history() {
    local scratch=$1 stage=$2
    run timeout 5s mcbtodo validate
    run timeout 5s mcbtodo outline --daemon
    capture "$scratch/$stage.focus" timeout 5s mcbtodo --timezone UTC timer report \
        --from "$focus_start" --to "$focus_end" --json
    capture "$scratch/$stage.run" timeout 5s mcbtodo workflow inspect "$workflow_run"
    capture "$scratch/$stage.trace" timeout 5s mcbtodo workflow trace "$workflow_run" 0
    capture "$scratch/$stage.artifact" timeout 5s mcbtodo workflow artifact "$workflow_run" 0
    run jq -e --arg unit "$work_unit" \
        '.session_count == 1 and any(.by_work_unit[]; .work_unit_id == $unit and .session_count == 1)' \
        "$scratch/$stage.focus"
    run jq -e --arg id "$workflow_run" '.id == $id and .state == "waiting"' "$scratch/$stage.run"
    run jq -e '.trace.node == "prepare" and .trace.outcome == "success"' "$scratch/$stage.trace"
    run grep -Fx '# Review the Sv39 mapping evidence' "$scratch/$stage.artifact"
    if [[ $stage != before ]]; then
        local record
        for record in focus run trace artifact; do
            run cmp "$scratch/before.$record" "$scratch/$stage.$record"
        done
    fi
}

exercise() {
    local scratch=$1
    local pkg="mcbtodo-linux-$arch.tar.gz"
    local prefix="$scratch/cargo-prefix" unit="$XDG_CONFIG_HOME/systemd/user/mcbtodo-daemon.service"
    local pkg_prefix="$scratch/archive" archive="$artifacts/candidate/$pkg"
    local vault="$HOME/.mcbtodo/vault" seed_source="$older_source" bin revision attempt found=0
    local receipts="$artifacts/lifecycle"
    run mkdir -p "$receipts"
    if [[ $(<"$artifacts/phase0.status") != 0 ]]; then
        printf 'SKIP: Phase 0 build/package failed, using candidate for fresh/reinstall scenarios only\n'
        seed_source=$current_source
    fi
    trap 'stop_daemon || true' EXIT
    printf '\n=== Native archive extraction into scratch prefix ===\n'
    install_archive "$current_source" "$archive" "$pkg_prefix"
    if [[ $seed_source == "$older_source" ]]; then
        install_archive "$older_source" "$artifacts/phase0/$pkg" "$scratch/archive-old"
    fi
    (
        export PATH="$pkg_prefix/usr/bin:$PATH"
        for bin in "${bins[@]}"; do
            run command -v "$bin"
            run test "$(command -v "$bin")" = "$pkg_prefix/usr/bin/$bin"
        done
        run mcbtodo --help
        run mcbtodo-daemon --help
        expect 1 timeout 5s mcbtodo-worker </dev/null
        export HOME="$scratch/archive-home"
        trap 'stop_daemon || true' EXIT
        run mkdir "$HOME"
        run mcbtodo init
        run cp -a "$current_source/tests/fixtures/vault/." "$HOME/.mcbtodo/vault/"
        run mcbtodo validate
        start_daemon
        run timeout 5s mcbtodo outline --daemon
        stop_daemon
    )

    printf '\n=== Incomplete package and destination collision ===\n'
    run mkdir "$scratch/incomplete"
    run ln -s "$current_source/target/release/mcbtodo" "$scratch/incomplete/mcbtodo"
    run ln -s "$current_source/target/release/mcbtodo-daemon" "$scratch/incomplete/mcbtodo-daemon"
    expect 1 cargo_in "$current_source" xtask package --bin-dir "$scratch/incomplete" \
        --out-dir "$scratch/incomplete-output"
    run test ! -e "$scratch/incomplete-output/$pkg"
    run mkdir -p "$scratch/archive-collision/usr/bin"
    printf 'user-owned archive destination\n' >"$scratch/archive-collision/usr/bin/mcbtodo"
    run tar -xzf "$archive" -C "$scratch/archive-collision"
    run cmp "$scratch/archive-collision/usr/bin/mcbtodo" "$pkg_prefix/usr/bin/mcbtodo"
    printf 'GAP: documented plain tar overwrote a preexisting destination file in isolation\n'

    printf '\n=== Fresh Cargo install at the candidate SHA ===\n'
    local fresh_prefix="$scratch/fresh"
    (
        export PATH="$fresh_prefix/bin:$PATH"
        run mkdir "$scratch/fresh-home"
        cargo_install "$current_source" "$fresh_prefix"
        verify_path "$fresh_prefix"
        run env HOME="$scratch/fresh-home" mcbtodo init
        run cp -a "$current_source/tests/fixtures/vault/." "$scratch/fresh-home/.mcbtodo/vault/"
        run env HOME="$scratch/fresh-home" mcbtodo --timezone UTC validate
    )

    printf '\n=== Cargo-managed lifecycle in one prefix ===\n'
    export PATH="$prefix/bin:$PATH"
    run mkdir -p "$prefix/bin" "$(dirname -- "$unit")"
    printf 'unowned prefix sentinel\n' >"$prefix/keep.txt"
    printf 'unowned HOME sentinel\n' >"$HOME/keep.txt"
    printf 'unrelated user unit\n' >"$(dirname -- "$unit")/other.service"
    printf 'preexisting user binary\n' >"$prefix/bin/mcbtodo"
    expect 101 cargo_in "$seed_source" install --offline --locked --root "$prefix" --path apps/mcbtodo
    run grep -Fx 'preexisting user binary' "$prefix/bin/mcbtodo"
    run unlink "$prefix/bin/mcbtodo"
    cargo_install "$seed_source" "$prefix"
    verify_path "$prefix"
    capture "$scratch/before.bins" sha256sum "$prefix/bin/"{mcbtodo,mcbtodo-daemon,mcbtodo-worker}
    (umask 022; run mcbtodo-daemon install-service)
    run test "$(stat -c %a "$unit")" = 644
    run diff -u <(sed "s:^ExecStart=.*:ExecStart=\"$prefix/bin/mcbtodo-daemon\":" \
        "$seed_source/apps/mcbtodo-daemon/assets/mcbtodo-daemon.service") "$unit"
    printf '\n# user modification for no-clobber check\n' >>"$unit"
    run mcbtodo init
    printf '\n# user modification for preservation check\n' >>"$HOME/.config/mcbtodo/config.toml"
    # Seed only public fixture data. Installer steps use their published entry points.
    run cp -a "$seed_source/tests/fixtures/vault/." "$vault/"
    run mcbtodo --timezone UTC validate
    capture "$scratch/revision" mcbtodo workflow publish \
        "$current_source/tests/fixtures/workflow-history/graph.yaml"
    revision=$(<"$scratch/revision")
    [[ $revision =~ ^[0-9a-f]{64}$ ]]
    start_daemon
    focus_start=$(date -u +%F)
    run mcbtodo timer start --unit "$work_unit" --json
    sleep 2
    run mcbtodo timer stop --json
    focus_end=$(date -u +%F)
    run mcbtodo workflow run "$revision" --run-id "$workflow_run"
    for ((attempt=0; attempt<50; attempt++)); do
        capture "$scratch/await" timeout 5s mcbtodo workflow inspect "$workflow_run"
        if jq -e '.state == "waiting"' "$scratch/await" >/dev/null; then
            found=1
            break
        fi
        sleep 0.2
    done
    run test "$found" = 1
    check_history "$scratch" before
    stop_daemon
    run data_manifest "$scratch" "$scratch/before.data"
    run cat "$scratch/before.data"
    run sha256sum "$scratch/before.data"
    run vault_manifest "$vault" "$scratch/before.vault"
    run sha256sum "$scratch/before.vault"

    printf '\n=== Repeat Cargo install and refuse to overwrite the edited user unit ===\n'
    cargo_install "$seed_source" "$prefix"
    run sha256sum -c "$scratch/before.bins"
    expect 1 mcbtodo-daemon install-service
    run mcbtodo init
    run data_manifest "$scratch" "$scratch/repeat.data"
    run cmp "$scratch/before.data" "$scratch/repeat.data"

    printf '\n=== Candidate replacement with the documented same-version --force ===\n'
    cargo_install "$current_source" "$prefix" --force
    verify_path "$prefix"
    capture "$scratch/after.bins" sha256sum "$prefix/bin/"{mcbtodo,mcbtodo-daemon,mcbtodo-worker}
    if [[ $seed_source == "$older_source" && $candidate != "$phase0" ]]; then
        for bin in "${bins[@]}"; do
            expect 1 cmp <(grep -F "  $prefix/bin/$bin" "$scratch/before.bins") \
                <(grep -F "  $prefix/bin/$bin" "$scratch/after.bins")
        done
    fi
    expect 1 mcbtodo-daemon install-service
    start_daemon
    check_history "$scratch" upgrade
    stop_daemon
    run data_manifest "$scratch" "$scratch/upgrade.data"
    run cmp "$scratch/before.data" "$scratch/upgrade.data"

    printf '\n=== Cargo uninstall and reinstall ===\n'
    expect 2 mcbtodo-daemon uninstall-service
    run cargo uninstall --offline --root "$prefix" "${bins[@]}"
    hash -r
    for bin in "${bins[@]}"; do
        run test ! -e "$prefix/bin/$bin"
        local resolved
        resolved=$(command -v "$bin") || true
        run test "$resolved" != "$prefix/bin/$bin"
    done
    capture "$scratch/uninstalled.packages" cargo install --list --root "$prefix"
    run test ! -s "$scratch/uninstalled.packages"
    run test -f "$unit"
    run test ! -x "$prefix/bin/mcbtodo-daemon"
    run data_manifest "$scratch" "$scratch/uninstalled.data"
    run cmp "$scratch/before.data" "$scratch/uninstalled.data"
    cargo_install "$current_source" "$prefix"
    verify_path "$prefix"
    run sha256sum -c "$scratch/after.bins"
    start_daemon
    check_history "$scratch" reinstall
    stop_daemon
    run data_manifest "$scratch" "$scratch/reinstall.data"
    run cmp "$scratch/before.data" "$scratch/reinstall.data"
    run sha256sum "$scratch/reinstall.data"
    run vault_manifest "$vault" "$scratch/reinstall.vault"
    run cmp "$scratch/before.vault" "$scratch/reinstall.vault"
    run sha256sum "$scratch/reinstall.vault"
    run cp "$scratch"/{before,upgrade,reinstall}.{focus,run,trace,artifact} \
        "$scratch"/{before,repeat,upgrade,uninstalled,reinstall}.data \
        "$scratch"/{before,reinstall}.vault "$scratch"/{before,after}.bins "$receipts/"
    systemd_isolation_probe "$scratch"
    printf 'offline_replay_exit=0\n'
}

verify_candidate() {
    local repo=$1 status=0
    run bash -n "$repo/distro/release/replay-linux-install.sh"
    cargo_in "$current_source" xtask agent validate || status=1
    cargo_in "$current_source" xtask check || status=1
    cargo_in "$current_source" run --offline --locked -- --vault examples/vault \
        --timezone Asia/Shanghai validate || status=1
    smoke_candidate || status=1
    printf 'repository_checks_exit=%d\n' "$status"
    return "$status"
}

smoke_candidate() (
    # The stdio plugin probe is built beside the extracted binaries. The
    # production Worker requires its canonical path to have protected
    # ancestors, so extracting below world-writable /tmp is not sufficient.
    local unpack
    unpack=$(mktemp -d "$(dirname -- "$artifacts")/smoke.XXXXXXXX") || return
    trap 'find "$unpack" -depth -delete' EXIT
    install_archive "$current_source" "$artifacts/candidate/mcbtodo-linux-$arch.tar.gz" \
        "$unpack/archive" || return
    cargo_in "$current_source" xtask smoke --bin-dir "$unpack/archive/usr/bin" --sandbox
)

prepare() {
    local rust_cache=$1
    run mkdir -p "$CARGO_HOME/registry"
    # Copy cached inputs only. Offline Cargo may write to its registry/source
    # cache, so it must own a disposable copy even when serving cached crates.
    run cp -a --reflink=auto "$rust_cache/registry/cache" \
        "$rust_cache/registry/index" "$CARGO_HOME/registry/"
    extract_source "$phase0" "$older_source"
    extract_source "$candidate" "$current_source"

    local old_status=0
    build_release "$older_source" "$artifacts/phase0" || old_status=$?
    printf 'phase0_build_and_package_exit=%d\n' "$old_status"
    printf '%d\n' "$old_status" > "$artifacts/phase0.status"
    build_release "$current_source" "$artifacts/candidate"
}

isolated() {
    local mode=$1 source_repo=$2 scratch=$3 rust_cache=$4
    candidate=$5
    arch=$6
    local replay_root="$source_repo/target/linux-install-replay/$candidate"
    artifacts="$replay_root/artifacts"
    older_source="$replay_root/source-phase0"
    current_source="$replay_root/source-candidate"
    mkdir -m 700 "$HOME" "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME" \
        "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR" "$TMPDIR"
    printf 'baseline=%s\nphase0=%s\ncandidate=%s\nscratch=%s\n' \
        "$baseline" "$phase0" "$candidate" "$scratch"
    run sha256sum "$source_repo/distro/release/replay-linux-install.sh"
    run date -u +'%FT%TZ'
    run uname -srm
    run cargo --version
    run rustc --version
    run bwrap --version || true
    run nu --version || true
    run /usr/lib/systemd/systemd --version || true
    if [[ $mode == all || $mode == prepare ]]; then
        prepare "$rust_cache"
    fi
    if [[ $mode == all || $mode == exercise ]]; then
        exercise "$scratch"
    fi
    if [[ $mode == verify ]]; then
        verify_candidate "$source_repo"
    fi
    if [[ $mode == smoke ]]; then
        smoke_candidate
    fi
}

main() {
    local mode=${1:-all}
    if [[ $# -gt 2 || ! $mode =~ ^(all|prepare|exercise|verify|smoke)$ ]]; then
        printf 'Usage: %s [all|prepare|exercise|verify|smoke] [full Git SHA]\n' "$0" >&2
        return 2
    fi
    candidate=${2:-$baseline}
    [[ $candidate =~ ^[0-9a-f]{40}$ && $(uname -s) == Linux ]] || return 2
    arch=$(uname -m)
    [[ $arch =~ ^(aarch64|x86_64)$ ]] || return 2
    local source_repo rust_cache rust_bin replay_root
    source_repo=$(git -C "$(dirname -- "$0")" rev-parse --show-toplevel)
    cd "$source_repo"
    run git cat-file -e "$candidate^{commit}"
    run git cat-file -e "$phase0^{commit}"
    rust_cache=${CARGO_HOME:-$HOME/.cargo}
    if command -v rustup >/dev/null; then
        rust_bin=$(dirname -- "$(rustup which cargo)")
    else
        rust_bin=$(dirname -- "$(command -v cargo)")
    fi
    replay_root="$source_repo/target/linux-install-replay/$candidate"
    if [[ $mode == all || $mode == prepare ]]; then
        mkdir -p "$(dirname -- "$replay_root")"
        mkdir "$replay_root"
        mkdir "$replay_root/artifacts"
    fi
    [[ -d $replay_root/artifacts ]]
    local scratch
    scratch=$(mktemp -d /tmp/mcbtodo-i.XXXXXXXX)
    trap "find $(printf '%q' "$scratch") -depth -delete" EXIT

    # Give the subprocess its own home and empty initial environment, including
    # desktop buses, credentials, Cargo configuration and compiler wrappers.
    local status=0
    env -i PATH="$rust_bin:/usr/bin:/bin" LC_ALL=C TZ=UTC HOME="$scratch/home" \
        XDG_CONFIG_HOME="$scratch/xdg-config" XDG_CACHE_HOME="$scratch/xdg-cache" \
        XDG_DATA_HOME="$scratch/xdg-data" XDG_STATE_HOME="$scratch/xdg-state" \
        XDG_RUNTIME_DIR="$scratch/xdg-run" TMPDIR="$scratch/tmp" \
        CARGO_HOME="$replay_root/cargo-home" CARGO_NET_OFFLINE=true \
        bash -c 'source "$1"; shift; isolated "$@"' replay \
        "$source_repo/distro/release/replay-linux-install.sh" \
        "$mode" "$source_repo" "$scratch" "$rust_cache" "$candidate" "$arch" \
        2>&1 | tee "$replay_root/artifacts/$mode.log" || status=$?
    printf '%s_exit=%d\n' "$mode" "$status" | tee -a "$replay_root/artifacts/$mode.log"
    return "$status"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    main "$@"
fi
