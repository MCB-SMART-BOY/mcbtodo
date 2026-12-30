# 找到命令对应的代码

## Cargo packages

0.12.3 发行时有 18 个公开包。当前源码另有 OpenCode、Pi 和 OMP 三个会话适配包，仅在本地配套构建中使用。只装程序，选 [mcbtodo](../apps/mcbtodo/README.md)。要从 Rust 访问运行中的工作区，优先用 [mcbtodo-client](../crates/client/README.md)。其余包分担核心实现，供维护者追踪一条命令。改动这些实现接口时需要一起核对调用方。版本看[配对表](compatibility.md)。

下面按一次请求到达的地方分组。包名链接到源码树里的短指南，里面有具体的操作或测试。传给 `cargo -p` 的是包名，Rust 导入时把连字符换为下划线，例如 `mcbtodo_domain`。

### 人和客户端从哪里进入

| 入口 | 能验证什么 |
| --- | --- |
| [mcbtodo](../apps/mcbtodo/README.md) | 一个程序运行 CLI、TUI、MCP 和 Linux 服务。用两项工作观察解锁和撤回 |
| [mcbtodo-tui](../crates/tui/README.md) | 在终端里操作同一库。用 `mcbtodo tui` 启动 |
| [mcbtodo-client](../crates/client/README.md) | 用 SDK 查阅、预览和提交，按原请求找回回执 |
| [mcbtodo-protocol](../crates/protocol/README.md) | 编解码工作区协议，区分明确拒绝与已发送但结果未明 |
| [mcbtodo-platform](../crates/platform/README.md) | 设备路径、工作区识别、进程间连接和本机所有权 |

### 谁决定能做什么，何时保存

| 包 | 用途 |
| --- | --- |
| [mcbtodo-domain](../crates/domain/README.md) | 计算直接前置、工作状态和可执行性 |
| [mcbtodo-application](../crates/application/README.md) | 按身份和范围处理业务请求，裁剪可见结果 |
| [mcbtodo-meros-adapter](../crates/meros-adapter/README.md) | 验证和更新只读依赖图，查询传递关系 |
| [mcbtodo-vault](../crates/vault/README.md) | 本机独占工作区、内容对象、独立 Markdown Vault |
| [mcbtodo-storage-sqlite](../crates/storage-sqlite/README.md) | 保存工作区事务、回执、执行记录和设备数据 |
| [mcbtodo-local](../crates/local/README.md) | 核心离线编辑 Markdown、提案和保存视图 |

### 工作流如何调用外部程序

| 包 | 用途 |
| --- | --- |
| [mcbtodo-workflow](../crates/workflow/README.md) | 编译、用样本模拟、发布和计算触发条件 |
| [mcbtodo-daemon](../apps/mcbtodo-daemon/README.md) | 持有 Linux 工作区，响应请求、调度和监督执行 |
| [mcbtodo-worker](../apps/mcbtodo-worker/README.md) | 在子进程中进行一次被监督的尝试 |
| [mcbtodo-ports](../crates/ports/README.md) | 定义提供方输入、取消和结果类型 |
| [mcbtodo-execution](../crates/execution/README.md) | 核对发布版本授权并调用脚本或 Agent |
| [mcbtodo-plugin](../crates/plugin/README.md) | 用带长度的标准输入输出消息实现外部插件 |
| [mcbtodo-agent-codex](../crates/agent-codex/README.md) | Codex App Server 的会话、审批及历史核对，也供工作流隔离目录内的单次调用使用 |
| [mcbtodo-agent-opencode](../crates/agent-opencode/README.md) | OpenCode 的 ACP 会话、命令更新和权限答复 |
| [mcbtodo-agent-pi](../crates/agent-pi/README.md) | Pi 的 RPC 对话、原生命令与会话统计 |
| [mcbtodo-agent-omp](../crates/agent-omp/README.md) | Oh My Pi 的 RPC v2 握手、分片、工具与上下文查询 |

[图形工作台](https://github.com/MCB-SMART-BOY/mcbtodo-desktop)独立发行。当前工作台的[Android 宿主](../apps/android-owner/README.md)与[旧预览版迁出工具](../apps/android/README.md#构建旧预览版迁出工具)用途不同。后者只用于取回旧 `.preview` 数据。开发命令 `cargo +stable xtask` 来自仓内私有包 `mcbtodo-xtask`。

## Runtime names

`mcbtodo-daemon.service` 启动 `mcbtodo serve`，在用户状态目录使用 `mcbtodo-daemon.sock` 和 `mcbtodo-daemon.lock`。连接问题见[用户服务排查](../deploy/systemd/README.md)。服务按需重新执行自身启动 Worker，宿主无需同名辅助程序。

## crates.io package rules

工作区内部依赖同时声明 `path` 和 `version`。本地用相对路径，发布后从 registry 解析。0.7.0 当时发布了 17 个包，今天的发布范围以 `cargo +stable xtask publish-plan` 为准。`mcbtodo-xtask` 留在仓库内，`mcbtodo-desktop` 在独立仓库[联调同级 SDK](dependency-maintenance.md#desktop-gui-dependencies)，正式发行前切换为 crates.io 上的精确版本。

更新包名或新增包时同步检查工作区成员、描述、仓库 URL、docs.rs 目标、[许可证](licensing.md)和[发行包清单](../distro/README.md)。在配套上游发布后，从干净的发行检出运行 `cargo xtask crate-check`，解包编译并检查每份归档的来源与许可文件。发布准备会额外执行发布预演。上传顺序见[发布工作流](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.3/.agents/workflows/release.md)。
