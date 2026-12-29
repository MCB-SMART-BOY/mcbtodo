# mcbtodo-tui

The terminal interface for [mcbtodo 0.12.2](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.2) shows which work can start and what still blocks it. You can inspect dependencies, schedule work and review an agent's proposed changes with the keyboard.

**Run it with `mcbtodo tui`.** The `mcbtodo-tui` crate contains the interface library. The `mcbtodo` package supplies the executable. For a Rust program that needs to read or change work, start with [mcbtodo-client 0.15.0](https://docs.rs/mcbtodo-client/0.15.0/mcbtodo_client/).

## Try one dependency

On Linux, put the `mcbtodo` binary from the matching release archive on your `PATH`. Check that `mcbtodo --version` prints `mcbtodo 0.12.2`. Use Bash in an interactive UTF-8 terminal. No desktop, model or sign-in is required.

A film festival needs to check subtitles (`核对字幕`) before the full screening test (`全片试放`). This example creates a temporary SQLite workspace, prints its location and runs a service just for the demo. Read the keys below before pasting the block.

1. Press **F8**. The subtitle check is available (`可开始`). The screening test is blocked (`等待前置`). Select the screening test with the arrow keys and press **F9** to see the link.
2. Press **F8** again and select `核对字幕`. Imagine you have checked the subtitles against the film. Press **x** once. This saves immediately. The screening test becomes available. It stays unfinished, even if focus moves to it.
3. Press **u** right away to undo that completion, then **q** to quit. The last `why` should again report `[blocked]` with the subtitle check's ID. If you quit before undoing, it reports `[ready]`.

```bash
(
  set -eu
  core=$(realpath "$(type -P mcbtodo)")
  demo=$(mktemp -d /tmp/tmp.XXXXXXXXXX)
  cd "$demo"
  export XDG_DATA_HOME="$demo/data" XDG_CACHE_HOME="$demo/cache"
  export HOME="$demo" XDG_CONFIG_HOME="$demo/config" XDG_STATE_HOME="$demo/state"
  unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR XDG_RUNTIME_DIR
  printf 'HOME=%s\n' "$HOME"
  "$core" workspace init 影展
  sub=$("$core" add 核对字幕 --ids)
  showing=$("$core" add 全片试放 --after "$sub" --ids)
  "$core" why "$showing"
  "$core" serve &
  pid=$!
  trap 'kill "$pid" 2>/dev/null || true' EXIT
  for i in {1..100}; do
    test -S "$HOME/.mcbtodo/state/mcbtodo-daemon.sock" && break
    kill -0 "$pid"
    sleep 0.05
  done
  test -S "$HOME/.mcbtodo/state/mcbtodo-daemon.sock"
  "$core" tui
  "$core" why "$showing"
)
```

The script stops its own service when the subshell exits. The temporary directory remains for inspection. If the service fails to start, check its diagnostic and the printed path. Keep the same home and binary for all commands in one workspace. After a lost reply, check the original request in **Y** (activity), then press **r** to refresh before deciding whether to act again.

## Where the interface fits

- The SQLite session uses `mcbtodo_client::desk::Desk`. A shared plan can be saved for review while the live schedule stays unchanged. Confirm only the changes you intend to apply.
- An existing standalone Markdown workspace has its own commands and history. Open it explicitly with `mcbtodo tui --markdown`.
- This library follows the core release. Its Rust entry points may change between releases. Build and test it in the matching repository checkout with `cargo +stable test --locked -p mcbtodo-tui`.

[Terminal guide](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/tui-daily.md) · [Implementation notes](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/tui-design.md) · [Contributing](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/CONTRIBUTING.md) · [Apache-2.0](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/LICENSE)
