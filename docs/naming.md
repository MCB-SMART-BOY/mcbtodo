# 找到命令对应的代码

## Cargo packages

核心程序名为 `mcbtodo`。服务、MCP 和交互终端共用这个入口。仓库根目录的 `cargo run` 默认启动 `mcbtodo`。传给 `cargo -p` 的是包名，Rust 导入时把连字符换为下划线，例如 `mcbtodo_domain`。

| Cargo 包名 | 源码目录 | 程序或用途 |
| --- | --- | --- |
| `mcbtodo` | `apps/mcbtodo` | 唯一的非 GUI 产品程序 `mcbtodo` |
| `mcbtodo-daemon` | `apps/mcbtodo-daemon` | Linux 服务库，由 `mcbtodo serve` 启动 |
| `mcbtodo-worker` | `apps/mcbtodo-worker` | Linux 执行库，由服务启动独立子进程 |
| `mcbtodo-desktop` | [独立仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) | `mcbtodo-desktop` (独立桌面) |
| `mcbtodo-agent-codex` | `crates/agent-codex` | 库 |
| `mcbtodo-plugin` | `crates/plugin` | 库 |
| `mcbtodo-meros-adapter` | `crates/meros-adapter` | Meros 投影与图服务适配器 |
| `mcbtodo-application` | `crates/application` | 库 |
| `mcbtodo-client` | `crates/client` | 独立 Rust SDK |
| `mcbtodo-local` | `crates/local` | 核心 CLI 和 TUI 共用的离线适配库 |
| `mcbtodo-domain` | `crates/domain` | 库 |
| `mcbtodo-execution` | `crates/execution` | 库 |
| `mcbtodo-platform` | `crates/platform` | 库 |
| `mcbtodo-ports` | `crates/ports` | 库 |
| `mcbtodo-protocol` | `crates/protocol` | 库 |
| `mcbtodo-storage-sqlite` | `crates/storage-sqlite` | 库 |
| `mcbtodo-tui` | `crates/tui` | 库 |
| `mcbtodo-vault` | `crates/vault` | 库 |
| `mcbtodo-workflow` | `crates/workflow` | 库 |
| `mcbtodo-xtask` | `xtask` | `xtask` (仅仓库开发使用) |

## Runtime names

`mcbtodo-daemon.service` 启动 `mcbtodo serve`，在用户状态目录使用 `mcbtodo-daemon.sock` 和 `mcbtodo-daemon.lock`。连接问题见[用户服务排查](../deploy/systemd/README.md)。服务按需重新执行自身启动 Worker，宿主无需同名辅助程序。

## crates.io package rules

工作区内部依赖同时声明 `path` 和 `version`。本地用相对路径，发布后从 registry 解析。0.7.0 从根工作区向 crates.io 发布了 17 个包。`mcbtodo-xtask` 留在仓库内，`mcbtodo-desktop` 在独立仓库按精确版本从 crates.io 依赖 `mcbtodo-client`。

更新包名或新增包时同步检查工作区成员、描述、仓库 URL、docs.rs 目标、[许可证](licensing.md)和[发行包清单](../distro/README.md)。从干净检出运行 `cargo package --workspace --locked --exclude mcbtodo-xtask`，再执行 `cargo xtask verify-crate-packages`，检查每份归档的来源与许可文件。发布准备会从归档构建并执行发布预演。上传顺序见[发布工作流](../.agents/workflows/release.md)。
