# mcbtodo

在终端里安排一天，用 Markdown 记录说明。`mcbtodo today` 查看今天，`mcbtodo next` 找到现在能开始的工作，`mcbtodo why` 解释一件事卡在哪里。完成前置任务时，mcbtodo 会列出刚刚解锁的工作。

[文档目录](docs/README.md) · [安装与升级](distro/README.md) · [日常操作](docs/daily-loop.md) · [数据恢复](docs/recovery-daily.md) · [设计书](docs/design.md)

**[下载 mcbtodo 0.7.4](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.4)** · [本次变化与升级](docs/release-0.7.4.md) · [English quick start](#english-quick-start)

**从 0.7.0 至 0.7.3 升级无需转换工作区。** 0.7.4 更新了 [Meros 图计算依赖](docs/meros-integration.md)。维护者可用[固定样例回放](docs/engineering.md#重构期间必须保住的行为)核对两个版本的任务查询、过期写入拒绝、重启与投影结果。

**核心 0.7.4 配套 [SDK 0.8.3](https://crates.io/crates/mcbtodo-client/0.8.3)。** SDK 0.8.2 要求核心 0.7.3。**[SDK 0.8.1](https://crates.io/crates/mcbtodo-client/0.8.1) 和 [Desktop 0.8.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.8.0) 要求核心 0.7.2。** 升级前核对[版本配对表](docs/release-0.7.4.md#版本配对)。

在 Linux 上，`mcbtodo` 运行终端命令，`mcbtodo serve` 启动后台服务，[`mcbtodo-desktop`](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 打开独立桌面。[系统包](distro/README.md)分开安装。只升级或移除桌面会保留核心和用户服务。切换核心版本前先确认匹配的桌面与 SDK。

## 试用单根工作区

Linux CLI、TUI、GUI 和 MCP 共用一个 SQLite 工作区。可以在工作台安排一天，从根或任一子范围进入独立会话，还可以跨客户端拟定、调整、部分采纳和撤回计划。用 `cargo xtask smoke resident` 运行隔离的两日演练，或跟着[建库示例](examples/README.md)亲自试用。首次创建空的默认库用 `mcbtodo workspace init 我的工作`。在该账户下启动同一次构建的 `mcbtodo serve`，之后 `mcbtodo today`、`mcbtodo next` 和 `mcbtodo calendar` 就会共享同一份状态。

根 Scope 管理工作、关系和文档。说明可以关联多项工作，工作也可以没有说明。旧库不会自动转换。当前 SQLite 契约与前一轮实验库不通用。启动 Daemon 后，用 `mcbtodo tui --chat` 或 `mcbtodo-desktop --chat` 进入会话。按 `Ctrl+S` 切换范围，`Ctrl+P` 打开共享计划。查看[从空库到跨客户端交接](docs/workspace-desk.md)和 [MCP 接入方式](docs/mcp-daily.md)。`mcbtodo shell` 打开同一个范围的命令会话。`/whoami` 显示当前 User，`/agent` 选择本机输入程序，`/ask` 显式提问。独立行动的 Agent 可用自己的 User 经 CLI 或 MCP 参与。见[连接 OpenCode 和 Codex](docs/scope-shell.md#连接-opencode-和-codex)与[会话、授权和撤权演练](docs/scope-shell.md)。工作流、专注和提醒仍在独立的 Markdown 入口。

[工作环境和集合](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#工作环境和集合) · [工作台实拍](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#工作台实拍)展示日程、依赖图和整体改期。按[桌面入门](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#在隔离目录试用)在隔离目录运行配套的核心和桌面程序。打开后确认建库，按 `A` 新建，`T` 安排，`X` 完成，`U` 撤回。无冲突的单项操作直接保存，多选排期和时间重叠先预览再确认。现有 0.3.1 SQLite 库需要先停止旧服务，再[升级到新目录](docs/migration.md#升级旧-sqlite-工作区)。另见[项目日期](docs/workspace-root.md#按日期找项目)、[依赖图草稿](docs/workspace-desk.md#从一份草稿创建依赖图)、[离线恢复](docs/migration.md)和[统一蓝图](docs/blueprint-review.md)。

## 从开发树构建

Rust 工具可以只依赖 [mcbtodo-client 默认 SDK](docs/client-sdk.md)。CLI、Shell、TUI、MCP、Agent 和 GUI 的可选入口见[各端操作对照表](docs/sdk-consumers.md)。[独立示例](examples/sdk-daily/src/main.rs)使用自己的 Cargo 工作区和锁文件。0.7.4 使用 IPC v3，需同步更新后台服务和客户端。

终端、后台服务和 Workflow Worker 共用一个可执行文件。[桌面仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 独立开发、构建、测试和发行，从 [crates.io](https://crates.io/crates/mcbtodo-client) 获取精确版本的 SDK。克隆该仓库后在其根目录执行 `cargo build --locked`，无需检出核心源码。运行时桌面通过 SDK 连接服务，分开安装时用绝对路径 `MCB_RUNTIME_DIR` 指定核心程序所在目录。在 Linux 上从源码启动核心时，请先确认已有工作区。

```sh
cargo build --locked -p mcbtodo
target/debug/mcbtodo --help
target/debug/mcbtodo serve
```

首次建库见[独立 HOME 演练](examples/README.md)。Cargo 和发行包都使用 `mcbtodo` 作为唯一的终端命令。使用 systemd 时按[服务迁移说明](deploy/systemd/README.md)核对启动路径。服务自己启动工作进程。详见[入口与进程边界](docs/architecture.md#一个核心程序多个进程)和[单文件运行与验证](docs/single-binary.md)。

<a id="开始使用"></a>

## 安装当前版本

Linux 的 0.7.4 核心可用[预编译归档](distro/README.md#选择安装包)、[Nix 配方](distro/nix/README.md)或从 [crates.io](https://crates.io/crates/mcbtodo/0.7.4) 安装。

```sh
cargo install --locked --version '=0.7.4' mcbtodo
```

桌面通过 `mcbtodo-client` 访问运行中的服务。切换版本前先阅读[停写与恢复说明](docs/release-0.7.4.md#升级核心或-sdk)。原 0.6.0 资料保存在[历史发行说明](docs/release-0.6.md)。macOS 和 Windows 仍提供各自的离线终端能力。

在 Linux 新账户或[隔离 HOME](docs/workspace-desk.md#从空库开始) 中，打开一个终端建立单根工作区，保持服务在前台运行。已有单根的用户跳过建库。已启用 [systemd 用户服务](deploy/systemd/README.md)时不要再启动第二个服务。

```sh
mcbtodo workspace init 我的工作
mcbtodo serve
```

在另一个终端使用同一个 HOME 创建两项工作。下面的命令会把示例写入该 HOME 的默认库，试用时可换成真实标题。

```sh
draft=$(mcbtodo add '准备资料' --ids)
review=$(mcbtodo add '审阅资料' --after "$draft" --ids)
mcbtodo why "$review"
mcbtodo next
mcbtodo done "$draft" --ids | mcbtodo show --stdin
```

先看到“审阅资料”在等“准备资料”。最后一行把**新解锁的编号**交给 `show`。需要撤回完成时用 `mcbtodo undo 完成提交UUID`。提交号在 `mcbtodo done 工作 --json` 的 `commit` 字段中，所有者也可从 `mcbtodo audit` 找回。详见[日常工作与批次](docs/workspace-resident.md)。

## 日历和任务

| 想做什么 | 从这里开始 |
| --- | --- |
| 一起看待处理、可执行和已安排的工作 | `mcbtodo workbench` 或 [`mcbtodo tui`](docs/workspace-desk.md) |
| 先收集，再安排、调整和完成 | [收件箱、日期、时间块与依赖](docs/workspace-resident.md) |
| 从昨天继续、重新打开或撤回完成 | [跨日和重试](docs/workspace-resident.md) |
| 让 Agent 起草，自己调整和采纳 | [MCP 接入](docs/mcp-daily.md) · [共享计划](docs/workspace-desk.md) |
| 使用独立 Markdown 库的月历、大纲和筛选 | [原日历](docs/calendar.md) · [工作项视图](docs/workitems.md) |

[查看 Markdown 工作台和部分采纳的存档截图](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#和-agent-一起审阅计划)。Arch 用户从应用菜单打开 [mcbtodo 桌面工作台](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)。独立桌面归档只含桌面端。组合包同时提供核心与桌面端。macOS 和 Windows 的前台验证范围见[平台矩阵](docs/architecture.md#平台验证范围)。

## 数据位置与设置

默认库在 `~/.mcbtodo/vault/`。支持停写后备份单根，隔离校验并恢复到新目录。换机后重新签发会话与授权。已发布的 0.3.1 只有 Markdown 备份命令，该路径还使用 `~/.mcbtodo/state/`。请先按[对应格式的换机手册](docs/migration.md)保留原件。

- 单根用 `--timezone Asia/Shanghai` 等明确选择显示时区，`mcbtodo workspace head` 查看根和版本，正文修订由 `mcbtodo workspace resource put` 显式接纳。
- 桌面按 `Ctrl+,` 打开[设置](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#打开桌面设置)，用 `Ctrl+F` 查找模型、服务与[范围授权](docs/scope-shell.md#在桌面核对成员授权)。
- Markdown 入口的 `:settings`、`:reload`、`mcbtodo doctor --json` 见[设置](docs/settings.md)和[服务排查](deploy/systemd/README.md)。

## 工作流

日常排期直接使用工作台。在独立的 Markdown 工作区中，需要按条件运行脚本或调用 Agent 时，阅读[工作流的发布、授权、执行与恢复](docs/workflows.md)。关闭 TUI 后，Daemon 仍可处理计时、提醒和工作流。

## English quick start

[Download 0.7.4](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.4) for x86_64 or AArch64. Check the matching `.sha256` file before extracting. This release updates the Meros graph dependencies. Workspaces from 0.7.0 through 0.7.3 need no data conversion. Install the [core and desktop packages](distro/README.md) separately. The [desktop project](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) builds and releases the client independently against the published [Rust SDK](https://crates.io/crates/mcbtodo-client). For independently versioned Arch packages, check the [AUR recipes](distro/aur/README.md). A [Nix recipe](distro/nix/README.md) builds the Linux core from the tagged release archive. The macOS and Windows downloads provide an offline CLI and a sample Markdown workspace.

Core 0.7.4 pairs with SDK 0.8.3. SDK 0.8.2 requires core 0.7.3. Desktop 0.8.0 and SDK 0.8.1 require core 0.7.2. Check this before replacing a running service.

To install just the Linux core, run `cargo install --locked --version '=0.7.4' mcbtodo`. Run `mcbtodo tui` to review the proposed workspace location before creating it. Rust applications can use the [client SDK](crates/client/README.md).

Before upgrading, stop the previous service and back up the entire workspace. Update scripts to call `mcbtodo` and `mcbtodo-desktop`. Restart the service with `mcbtodo serve` or the updated systemd user unit. All clients and the service must speak IPC v3. After a new write, keep the new workspace and recover using the current version.

## 开发

项目跟随最新 stable Rust，允许破坏性变更。新格式只维护一份当前契约，切换时明确可迁移的数据范围。升级前请保留原始副本。

Linux 上用 `cargo xtask replay --baseline /path/to/old/mcbtodo` 对照可信旧版与当前源码的日常命令、重启结果和投影快照。在干净检出中用 `cargo xtask crate-check` 打包、解包编译并检查各个 crate。参数与验收范围见[工程手册](docs/engineering.md)。

[Vault 格式与 Scope 语义](docs/vault-standard.md)和[工程架构](docs/vault-architecture.md)规定长期目标。源码实现见[单根 SQLite 工作区](docs/workspace-root.md)和[常驻查询与恢复实测](docs/workspace-resident.md)。现有库的目录约定见 [Markdown 文件布局](docs/vault-markdown.md)。

从[贡献指南](CONTRIBUTING.md)启动源码环境。了解一次修改如何抵达各个客户端，见[架构](docs/architecture.md)和 [Meros Runtime 集成](docs/meros-runtime.md)。[产品目标与蓝图](docs/blueprint-review.md)和[设计标准](docs/standards/README.md)单列，安装版行为以对应版本的命令帮助与操作指南为准。

[Apache-2.0](LICENSE) · [第三方材料](docs/third-party-notices.md) · [安全报告](SECURITY.md)
