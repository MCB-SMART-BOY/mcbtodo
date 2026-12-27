<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/logo-light.svg">
    <img src="assets/brand/logo-light.svg" alt="mcbtodo" width="322">
  </picture>
</h1>

在终端里安排一天，用 Markdown 记录说明。`mcbtodo today` 查看今天，`mcbtodo next` 找到现在能开始的工作，`mcbtodo why` 解释一件事卡在哪里。完成前置任务时，mcbtodo 会列出刚刚解锁的工作。

[文档目录](docs/README.md) · [安装与升级](distro/README.md) · [日常操作](docs/daily-loop.md) · [数据恢复](docs/recovery-daily.md) · [设计书](docs/design.md)

**[mcbtodo 核心发行](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.11.0)** · [桌面发行](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.12.0) · [Android GPUI 工作台](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.12.0) · [版本配对与升级](docs/release-0.11.md) · [English quick start](#english-quick-start)

**开发主线** 使用核心 0.12.0、SDK 与 Desktop 0.13.0、IPC 13，契约为 `segments-v2.plan-set-v2.vault-v1.errors-v1`。这些版本尚未发行。构建时按[开发指南](CONTRIBUTING.md#在本地运行)并排检出 `libmeros`、`meros` 和 `mcbtodo`，先运行 `cargo metadata --locked --format-version 1` 和 `cargo xtask verify`。请勿混用不同契约的客户端与服务。查看[提交结果与核对方法](docs/error-contract.md)。

**已发行的核心 0.11.0、SDK 0.12.0 和 Desktop 0.12.0 使用工作区 IPC 12。** 核对两端 `--build-info` 中的 `workspace_contract` 均为 `segments-v2.plan-set-v1.vault-v1`。已有工作区请先停写、备份，按[本次发行说明](docs/release-0.11.md)核对数据格式。

在 Linux、macOS 和 Windows 上，选择对应架构的[核心和桌面包](distro/README.md#按平台安装)，使用同一套 SQLite 工作台。macOS 和 Windows 上，桌面通过私有管道访问配套核心，同一进程内的窗口可共享工作区。其他进程无法接入。三平台均可[离线升级、备份和恢复 SQLite 工作区](docs/migration.md)，Windows 仅支持本机 NTFS 卷。常驻服务和外部 Agent 限 Linux。

在 Linux 上，`mcbtodo` 运行终端命令，`mcbtodo serve` 启动后台服务，[`mcbtodo-desktop`](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 打开独立桌面。[系统包](distro/README.md)分开安装。只升级或移除桌面会保留核心和用户服务。只升级核心时核对工作区协议，升级后重启服务。

**Windows** 可从[桌面发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)选择对应架构的 Desktop MSI。默认安装私有核心，已有核心时可以在安装界面取消该组件。[安装选项与 WinGet](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/distro/windows)

**Android**　日常使用 [GPUI 工作台 0.12.0（签名 APK）](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/android-v0.12.0/mcbtodo-android-0.12.0.apk)，内含本机核心。[发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.12.0)提供校验值。同包同签名更新时请保留原应用和数据。参见[本机备份与恢复](apps/android/README.md)。

## 试用单根工作区

Windows 默认使用 Desktop MSI 自带的私有核心。macOS 和 Windows 便携版用户请把同架构的核心程序放在桌面程序或 .app 旁边。打开桌面，选择空目录并确认建库。Windows 工作区必须位于本地 NTFS 卷。以下多客户端操作适用于 Linux。

Linux CLI、TUI、GUI 和 MCP 共用一个 SQLite 工作区。可以在工作台安排一天，从根或任一子范围进入独立会话，还可以跨客户端拟定、调整、部分采纳和撤回计划。用 `cargo xtask smoke resident` 运行隔离的两日演练，或跟着[建库示例](examples/README.md)亲自试用。首次创建空的默认库用 `mcbtodo workspace init 我的工作`。在该账户下启动同一次构建的 `mcbtodo serve`，之后 `mcbtodo today`、`mcbtodo next` 和 `mcbtodo calendar` 就会共享同一份状态。

根 Scope 管理工作、关系和文档。说明可以关联多项工作，工作也可以没有说明。旧库不会自动转换。用 `mcbtodo week --json` 按工作查看各段安排，用 `mcbtodo tui --week` 打开周视图。另见[资料来源与跨库引用](docs/vault-sources.md)。启动 Daemon 后，用 `mcbtodo tui --chat` 或 `mcbtodo-desktop --chat` 进入会话。按 `Ctrl+S` 切换范围，`Ctrl+P` 打开共享计划。查看[从空库到跨客户端交接](docs/workspace-desk.md)和 [MCP 接入方式](docs/mcp-daily.md)。`mcbtodo shell` 打开同一个范围的命令会话。`/whoami` 显示当前 User，`/agent` 选择本机输入程序，`/ask` 显式提问。独立行动的 Agent 可用自己的 User 经 CLI 或 MCP 参与。用 `mcbtodo agents` 查看程序，TUI 会话按 F2 打开原生终端或选择接收方。见[接入本机 Agent 和自制程序](docs/agent-programs.md)、[连接 OpenCode 和 Codex](docs/scope-shell.md#连接-opencode-和-codex)与[会话、授权和撤权演练](docs/scope-shell.md)。工作流、专注和提醒仍在独立的 Markdown 入口。

[工作环境和集合](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#工作环境和集合) · [工作台实拍](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#工作台实拍)展示日程、依赖图和整体改期。按[桌面入门](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#在隔离目录试用)在隔离目录运行配套的核心和桌面程序。打开后确认建库，按 `A` 新建，`T` 安排，`X` 完成，`U` 撤回。单项排期直接保存，同一时段可并行安排多项工作。多选排期先预览再确认。现有 0.3.1 SQLite 库需要先停止旧服务，再[升级到新目录](docs/migration.md#升级旧-sqlite-工作区)。另见[项目日期](docs/workspace-root.md#按日期找项目)、[依赖图草稿](docs/workspace-desk.md#从一份草稿创建依赖图)、[离线恢复](docs/migration.md)和[统一蓝图](docs/blueprint-review.md)。

## 按 Scope 共享工作区

Linux 服务默认只开放本机套接字。同机其他账号和跨设备成员可以用各自的会话票据通过 TLS 访问获授的 Scope。成员退出、重新加入或交接岗位时，工作区按当前有效的授权路径判断权限。见[服务配置和会话签发](docs/scope-authorization.md)、[十机交接演练](docs/scope-testing.md)。

## 从开发树构建

使用最新 Rust stable 和仓库的 `Cargo.lock`。根 [Cargo 工作区](Cargo.toml)通过 `cargo xtask quick` 和 `cargo xtask verify` 运行检查，见[工程手册](docs/engineering.md)。

Rust 工具可以只依赖 [mcbtodo-client 默认 SDK](docs/client-sdk.md)。CLI、Shell、TUI、MCP、Agent 和 GUI 的可选入口见[各端操作对照表](docs/sdk-consumers.md)。[独立示例](examples/sdk-daily/src/main.rs)使用自己的 Cargo 工作区和锁文件。自建客户端须使用匹配的 SDK，握手同时校验工作区协议版本与契约。

Linux 终端、后台服务和 Workflow Worker 共用一个可执行文件。[桌面仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 独立开发、测试和发行。源码联调时按[开发指南](CONTRIBUTING.md#在本地运行)并排检出核心、桌面、Meros 和 libmeros。桌面使用同级核心中的 SDK，在各自仓库运行 `cargo build --locked`。运行时桌面通过 SDK 连接服务，分开安装时用绝对路径 `MCB_RUNTIME_DIR` 指定核心程序所在目录。在 Linux 上从源码启动核心时，请先确认已有工作区。

```sh
cargo build --locked -p mcbtodo
target/debug/mcbtodo --help
target/debug/mcbtodo serve
```

首次建库见[独立 HOME 演练](examples/README.md)。Cargo 和发行包都使用 `mcbtodo` 作为唯一的终端命令。使用 systemd 时按[服务迁移说明](deploy/systemd/README.md)核对启动路径。服务自己启动工作进程。详见[入口与进程边界](docs/architecture.md#一个核心程序多个进程)和[单文件运行与验证](docs/single-binary.md)。

<a id="开始使用"></a>

## 安装当前版本

Linux 的核心安装方式包括[预编译归档](distro/README.md#选择安装包)、[Nix 配方](distro/nix/README.md)和 [crates.io](https://crates.io/crates/mcbtodo)。确认所选渠道提供目标版本后再安装。

```sh
cargo install --locked --version '=0.11.0' mcbtodo
```

桌面通过 `mcbtodo-client` 访问工作区。切换版本前先阅读[停写与恢复说明](docs/release-0.11.md)。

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
| 查看今日清单、周历、月历、工作项与关系图 | `mcbtodo workbench` 查看今日，[`mcbtodo tui`](docs/tui-daily.md) 中按 F6 到 F9 切换 |
| 先收集，再安排、调整和完成 | [收件箱、日期、时间块与依赖](docs/workspace-resident.md) |
| 从昨天继续、重新打开或撤回完成 | [跨日和重试](docs/workspace-resident.md) |
| 让 Agent 起草，自己调整和采纳 | [MCP 接入](docs/mcp-daily.md) · [共享计划](docs/workspace-desk.md) |
| 使用独立 Markdown 库的月历、大纲和筛选 | [原日历](docs/calendar.md) · [工作项视图](docs/workitems.md) |

[查看 Markdown 工作台和部分采纳的存档截图](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#和-agent-一起审阅计划)。Arch 用户从应用菜单打开 [mcbtodo 桌面工作台](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)。独立桌面归档只含桌面端。组合包同时提供核心与桌面端。macOS 和 Windows 的功能与验证范围见[平台矩阵](docs/architecture.md#平台验证范围)。

## 数据位置与设置

默认库在 `~/.mcbtodo/vault/`。Linux、macOS 和 Windows 支持停写后备份单根 SQLite 工作区、隔离校验并恢复到新目录。Markdown 备份和私有提案仅在 Unix 上可用。工作区副本不能替代已验证的备份。换机后重新签发会话与授权。已发布的 0.3.1 只有 Markdown 备份命令，该路径还使用 `~/.mcbtodo/state/`。请先按[对应格式的换机手册](docs/migration.md)保留原件。

- 单根用 `--timezone Asia/Shanghai` 等明确选择显示时区，`mcbtodo workspace head` 查看根和版本，正文修订由 `mcbtodo workspace resource put` 显式接纳。
- 在当前 Linux 源码构建的根范围会话输入 `/agent-root` 可核对原生 Agent 的工作目录。默认使用独立目录，可为[可信 Vault 的规则与技能](docs/scope-shell.md#让原生-agent-读取可信-vault-的规则和技能)开启只读访问。配套桌面版可在「会话 → Vault 权限」中另行开启[原生 CLI 查询和逐次审批写入](docs/scope-shell.md#通过原生会话访问本库)。
- 桌面按 `Ctrl+,` 打开[设置](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#打开桌面设置)，用 `Ctrl+F` 查找模型、服务与[范围授权](docs/scope-shell.md#在桌面核对成员授权)。
- Markdown 入口的 `:settings`、`:reload`、`mcbtodo doctor --json` 见[设置](docs/settings.md)和[服务排查](deploy/systemd/README.md)。

## 工作流

日常排期直接使用工作台。在独立的 Markdown 工作区中，需要按条件运行脚本或调用 Agent 时，阅读[工作流的发布、授权、执行与恢复](docs/workflows.md)。关闭 TUI 后，Daemon 仍可处理计时、提醒和工作流。

## English quick start

The development checkout requires sibling Git checkouts named `libmeros`, `meros` and `mcbtodo`. See [the paired revisions](.github/actions/checkout-meros/action.yml). Run `cargo metadata --locked --format-version 1` and `cargo xtask verify` from mcbtodo. Development core 0.12.0, SDK and Desktop 0.13.0 use IPC 13, incompatible with the published builds below.

Choose [core and desktop packages](distro/README.md#按平台安装) for Linux, macOS or Windows on x86_64 or ARM64. Use the SHA-256 listed in the release notes for MSI files or the corresponding `.sha256` file for archives. Core 0.11.0, SDK 0.12.0 and Desktop 0.12.0 require workspace IPC 12 and the `segments-v2.plan-set-v1.vault-v1` profile. Both IPC 11 previews are incompatible. Keep the original workspace and programs together for rollback. Compare `mcbtodo --build-info` and `mcbtodo-desktop --build-info`. Back up the workspace before upgrading. Older readers cannot open new execution records.

With a matching Desktop release on macOS, place `mcbtodo` next to `mcbtodo-desktop.app`. On Windows, the [Desktop MSI](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases) includes a private core by default. Only the portable ZIP requires placing `mcbtodo.exe` beside `mcbtodo-desktop.exe` or setting `MCB_RUNTIME_DIR`. Keep Windows workspaces on a local NTFS volume. Launch Desktop and select an empty directory for a new SQLite workspace. All windows for that workspace in one Desktop process share a private connection to the core. Other processes cannot join. Desktop and the matching core support [offline SQLite upgrades, backups and restores](docs/migration.md) on all three platforms. Stop every writer before copying the workspace. Markdown backups and private proposals require Unix. Resident services and external agents require Linux.

To install just the Linux core, run `cargo install --locked --version '=0.11.0' mcbtodo`. Run `mcbtodo tui` to review the proposed workspace location before creating it. Also see [Arch packages](distro/aur/README.md), the [Nix recipe](distro/nix/README.md) and the [client SDK](crates/client/README.md).

Before upgrading, resolve pending writes and close all clients and services. Keep your full workspace and verify a backup where supported. Avoid writing to separate copies. On Linux, restart the service with `mcbtodo serve` or the updated systemd user unit. For a previous SQLite workspace, follow the [migration instructions](docs/release-0.11.md) to create a new directory on a supported platform. Use only matching IPC 12 clients on the new workspace. After a new write, preserve the current workspace and use the current version for recovery.

## 开发

项目跟随最新 stable Rust。1.0 前允许破坏性变更，只维护当前 API、IPC 和存储格式。升级前请保留完整备份。

用 `cargo xtask quick` 做快速检查，提交前在对应平台运行 `cargo xtask verify`。准备发行时先按[依赖维护](docs/dependency-maintenance.md)切换到已发布的上游，再在干净的发行检出运行 `cargo xtask crate-check`。参数与验收范围见[工程手册](docs/engineering.md)。

[Vault 格式与 Scope 语义](docs/vault-standard.md)和[工程架构](docs/vault-architecture.md)规定长期目标。源码实现见[单根 SQLite 工作区](docs/workspace-root.md)和[常驻查询与恢复实测](docs/workspace-resident.md)。现有库的目录约定见 [Markdown 文件布局](docs/vault-markdown.md)。

从[贡献指南](CONTRIBUTING.md)启动源码环境。了解一次修改如何抵达各个客户端，见[架构](docs/architecture.md)和 [Meros Runtime 集成](docs/meros-runtime.md)。[产品目标与蓝图](docs/blueprint-review.md)和[设计标准](docs/standards/README.md)单列，安装版行为以对应版本的命令帮助与操作指南为准。

[Apache-2.0](LICENSE) · [第三方材料](docs/third-party-notices.md) · [安全报告](SECURITY.md)
