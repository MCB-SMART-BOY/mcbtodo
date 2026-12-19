# 找到命令对应的代码

## Cargo packages

在终端用 `mcb` 或 `mcbtodo` 调用同一套命令。仓库根目录的 `cargo run` 默认启动 `mcbtodo`。传给 `cargo -p` 的是包名，Rust 导入时把连字符换为下划线，例如 `mcbtodo_domain`。

| Cargo 包名 | 源码目录 | 程序或用途 |
| --- | --- | --- |
| `mcbtodo` | `apps/mcbtodo` | `mcbtodo` (默认), `mcb` |
| `mcbtodo-daemon` | `apps/mcbtodo-daemon` | `mcbtodo-daemon` |
| `mcbtodo-worker` | `apps/mcbtodo-worker` | `mcbtodo-worker` |
| `mcbtodo-desktop` | `desktop` (独立工作区) | `mcbtodo-gui` (桌面预览) |
| `mcbtodo-agent-codex` | `crates/agent-codex` | 库 |
| `mcbtodo-plugin` | `crates/plugin` | 库 |
| `mcbtodo-meros-adapter` | `crates/meros-adapter` | Meros 投影与图服务适配器 |
| `mcbtodo-application` | `crates/application` | 库 |
| `mcbtodo-client` | `crates/client` | 库 |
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

`mcbtodo-daemon.service` 启动 `mcbtodo-daemon`，在用户状态目录使用 `mcbtodo-daemon.sock` 和 `mcbtodo-daemon.lock`。连接问题见[用户服务排查](../deploy/systemd/README.md)。`mcbtodo-worker` 由服务按需启动。

## crates.io package rules

工作区内部依赖同时声明 `path` 和 `version`。本地用相对路径，发布后从 registry 解析。根工作区可发布 17 个包。`mcbtodo-xtask` 留在仓库内，`desktop/` 有独立清单。

更新包名或新增包时同步检查工作区成员、描述、仓库 URL、docs.rs 目标、[许可证](licensing.md)和[发行包清单](../distro/README.md)。从根目录运行 `cargo xtask verify-crate-packages`，再按包核对 `cargo package --list -p mcbtodo` 等清单。发布准备会从归档构建并执行发布预演。上传顺序见[发布工作流](../.agents/workflows/release.md)。
