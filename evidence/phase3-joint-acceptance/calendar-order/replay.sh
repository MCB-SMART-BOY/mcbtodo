#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
set -euo pipefail
umask 077
scripts=$(dirname "$(realpath "$0")")
bins=$(realpath "${1:?pass the CLI and daemon binary directory}")
fixture=$(realpath "${2:?pass the synthetic calendar Vault}")
run=$(mktemp -d /var/tmp/cal-order.XXXXXXXX)
printf 'Evidence directory %s\n' "$run"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME
mkdir -p "$run/runtime"
for mode in daemon tui; do
    mkdir -p "$run/$mode/.config/mcbtodo"
    printf 'timezone = "Asia/Shanghai"\n' > "$run/$mode/.config/mcbtodo/config.toml"
    env HOME="$run/$mode" XDG_RUNTIME_DIR="$run/runtime" "$bins/mcbtodo" init > "$run/$mode.init.log" 2>&1
done

vault="$run/daemon/.mcbtodo/vault"
socket="$run/daemon/.mcbtodo/state/mcbtodo-daemon.sock"
rmdir "$vault"
cp -a "$fixture" "$vault"
manifest() {
    (cd "$vault" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum)
}
manifest > "$run/vault.before.sha256"
sha256sum "$bins/mcbtodo" "$bins/mcbtodo-daemon" > "$run/binaries.sha256"
env HOME="$run/daemon" XDG_RUNTIME_DIR="$run/runtime" "$bins/mcbtodo-daemon" > "$run/daemon.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for _ in {1..100}; do
    kill -0 "$pid"
    [[ ! -S "$socket" ]] || break
    sleep .05
done
test -S "$socket"

rc=0
uv run --no-project "$scripts/order.py" "$run" "$bins/mcbtodo" "${3:-agenda}" > "$run/order.log" 2>&1 || rc=$?
printf '%s\n' "$rc" > "$run/order.exit"
cat "$run/order.log"
manifest > "$run/vault.after.sha256"
cmp "$run/vault.before.sha256" "$run/vault.after.sha256"
sha256sum -c "$run/binaries.sha256"
exit "$rc"
