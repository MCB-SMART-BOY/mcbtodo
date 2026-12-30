# mcbtodo · 让下一项工作等到前置完成

本地优先的工作管理工具。一个核心程序提供命令行、终端工作台、服务和 MCP。你可以独立使用，或把工作交给人或 AI Agent，审过结果后自己决定是否完成。

## 第一次试用

Linux 用户可[按平台下载](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.4)，也可用 Rust stable 运行 `cargo install --locked --version '=0.12.4' mcbtodo`。**已有工作区先[核对配对并备份](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/docs/release-0.12.4.md#升级和回退)**。升级时需要同时考虑运行中的服务与客户端。

用 `mcbtodo --version` 确认 PATH 中是 0.12.4。下面的 Bash 例子需要 jq，使用新的临时工作区，离线运行，保留打印出的目录。

```bash
(
  set -euo pipefail
  core=$(realpath "$(type -P mcbtodo)")
  demo=$(mktemp -d /tmp/tmp.XXXXXXXXXX)
  cd "$demo"
  export XDG_DATA_HOME="$demo/data" XDG_CACHE_HOME="$demo/cache"
  export HOME="$demo" XDG_CONFIG_HOME="$demo/config" XDG_STATE_HOME="$demo/state"
  unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR XDG_RUNTIME_DIR
  printf '演练目录 %s\n' "$demo"
  "$core" workspace init 影展
  "$core" add 核对字幕
  "$core" add 全片试放 --after 核对字幕
  "$core" why 全片试放
  "$core" next
  commit=$("$core" done 核对字幕 --json | jq -er .commit)
  "$core" next
  "$core" undo "$commit"
  "$core" why 全片试放
)
```

字幕没核对完，试放会显示 `[blocked]`。第一次 `next` 列出字幕。人确认字幕无误后，第二次 `next` 才列出试放。撤回这次完成后，试放重新等待。若第一步就找不到程序，先用 `type -a mcbtodo` 核对 PATH。写入发出后断线，请保留原请求编号，按[回执指南](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/docs/error-contract.md)处理。

## 继续用

- [终端操作](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/docs/tui-daily.md)与[常驻服务](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/docs/workspace-resident.md)可共用同一个 SQLite 库。
- [人工指派与复核](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/docs/human-led-work.md)演示怎样把一件工作交出去，又把最后的决定留给人。
- 在自己的应用中用 [Rust SDK 0.17.0](https://crates.io/crates/mcbtodo-client/0.17.0) 接入工作区 IPC 13。图形客户端见[独立桌面仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop)。
