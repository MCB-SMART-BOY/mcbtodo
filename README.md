# mcbtodo

在终端里安排一天，用 Markdown 记录说明。`mcb today` 查看今天，`mcb next` 找到现在能开始的工作，`mcb why` 解释一件事卡在哪里。完成前置任务时，mcbtodo 会列出刚刚解锁的工作。

[文档目录](docs/README.md) · [安装与升级](distro/README.md) · [日常操作](docs/daily-loop.md) · [数据恢复](docs/recovery-daily.md) · [设计书](docs/design.md)

从当前源码构建时，使用 `mcbtodo` 运行命令，用 `mcbtodo serve` 启动后台服务。下方 0.6.0 示例对应已发布版本。见[开发树构建步骤](#从开发树构建)和[单文件运行与验证](docs/single-binary.md)。

## 试用单根工作区

0.6.0 的 Linux CLI、TUI、GUI 和 MCP 共用一个 SQLite 工作区。可以在工作台安排一天，从根或任一子范围进入独立会话，还可以跨客户端拟定、调整、部分采纳和撤回计划。用 `cargo xtask smoke resident` 运行隔离的两日演练，或跟着[建库示例](examples/README.md)亲自试用。首次创建空的默认库用 `mcb workspace init 我的工作`。在该账户下启动同一次构建的 `mcbtodo-daemon`，之后 `mcb today`、`mcb next` 和 `mcb calendar` 就会共享同一份状态。

根 Scope 管理工作、关系和文档。说明可以关联多项工作，工作也可以没有说明。旧库不会自动转换。当前 SQLite 契约与前一轮实验库不通用。启动 Daemon 后，用 `mcb tui --chat` 或 `mcbtodo-gui --chat` 进入会话。按 `Ctrl+S` 切换范围，`Ctrl+P` 打开共享计划。查看[从空库到跨客户端交接](docs/workspace-desk.md)和 [MCP 接入方式](docs/mcp-daily.md)。`mcb shell` 打开同一个范围的命令会话。`/whoami` 显示当前 User，`/agent` 选择本机输入程序，`/ask` 显式提问。独立行动的 Agent 可用自己的 User 经 CLI 或 MCP 参与。见[连接 OpenCode 和 Codex](docs/scope-shell.md#连接-opencode-和-codex)与[会话、授权和撤权演练](docs/scope-shell.md)。工作流、专注和提醒仍在独立的 Markdown 入口。

[0.6.0 升级说明](docs/release-0.6.md) · [工作环境和集合](docs/gui-daily.md#工作环境和集合) ·  [工作台实拍](docs/gui-daily.md#工作台实拍)展示日程、依赖图和整体改期。按[桌面入门](docs/gui-daily.md#在隔离目录试用开发版)在隔离目录运行同一次构建的程序。打开后确认建库，按 `A` 新建，`T` 安排，`X` 完成，`U` 撤回。无冲突的单项操作直接保存，多选排期和时间重叠先预览再确认。现有 0.3.1 SQLite 库需要先停止旧服务，再[升级到新目录](docs/migration.md#升级旧-sqlite-工作区)。另见[项目日期](docs/workspace-root.md#按日期找项目)、[依赖图草稿](docs/workspace-desk.md#从一份草稿创建依赖图)、[离线恢复](docs/migration.md)和[统一蓝图](docs/blueprint-review.md)。


<a id="开始使用"></a>

## 从开发树构建

Rust 工具可以只依赖 [mcbtodo-client 默认 SDK](docs/client-sdk.md)。CLI、Shell、TUI、MCP、Agent 和 GUI 的可选入口见[各端操作对照表](docs/sdk-consumers.md)。[独立示例](examples/sdk-daily/src/main.rs)使用自己的 Cargo 工作区和锁文件。当前开发树的共享 IPC 版本已升至 3，需同步更新后台服务和客户端。

当前源码的终端、后台服务和 Workflow Worker 共用一个可执行文件。运行 `cargo xtask desktop-checkout ../mcbtodo-gui` 可导出[独立桌面工程](desktop/README.md)，在新目录执行 `cargo build --locked` 即可构建。桌面运行时通过 SDK 连接兼容的服务，分开安装时用绝对路径 `MCB_RUNTIME_DIR` 指定核心程序所在目录。下方 0.6.0 发布件使用旧的多程序布局，请勿混装。新源码用以下命令在 Linux 构建和启动。

```sh
cargo build --locked -p mcbtodo
target/debug/mcbtodo --help
target/debug/mcbtodo serve
```

首次建库见[独立 HOME 演练](examples/README.md)。Cargo 只生成 `mcbtodo`，Linux 发行包另提供短名链接 `mcb`。开发时将手册里的 `mcb` 换成 `mcbtodo`。使用 systemd 时按[服务迁移说明](deploy/systemd/README.md)核对启动路径。服务自己启动工作进程。详见[入口与进程边界](docs/architecture.md#一个核心程序多个进程)。

## 安装 0.6.0

在 [GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.6.0) 按平台和架构选择。各平台均提供 x86_64 和 ARM64 构建。见[文件对照与升级](docs/release-0.6.md)。

- **Linux 桌面**　Arch 系选择 [mcbtodo-bin](https://aur.archlinux.org/packages/mcbtodo-bin) 或[源码包](https://aur.archlinux.org/packages/mcbtodo)。其他发行版提供 DEB、RPM 和通用桌面归档。桌面可按需启动随附的服务，也可连接常驻服务。
- **Windows 和 macOS**　下载 `mcbtodo-cli-` 开头的离线终端包，在解压目录按照 `README.md` 查看随附示例。图形工作台和常驻服务的移植见 [#27](https://github.com/MCB-SMART-BOY/mcbtodo/issues/27)。
- **Linux 终端或服务器**　选择 `mcbtodo-linux-` 开头的终端归档，或用最新 stable Rust 和 C 编译工具链安装以下三个包。

```sh
cargo install --locked mcbtodo@0.6.0 mcbtodo-daemon@0.6.0 mcbtodo-worker@0.6.0
```

已有工作区请先读[升级说明](docs/release-0.6.md)。保持 CLI、Daemon 和 Worker 同版。`mcb` 与 `mcbtodo` 是同一个命令行程序的两个入口。

从源码构建时，Cargo 从 crates.io 获取 Meros，包含 `meros 0.3.1` 和 `meros-dag 0.1.0`。见[开发准备](CONTRIBUTING.md)和[依赖图接口变更](docs/meros-integration.md)。上面的安装命令使用已发布版本。

在 Linux 新账户或[隔离 HOME](docs/workspace-desk.md#从空库开始) 中，打开一个终端建立单根工作区，保持服务在前台运行。已有单根的用户跳过建库。已启用 [systemd 用户服务](deploy/systemd/README.md)时不要再启动第二个服务。

```sh
mcb workspace init 我的工作
mcbtodo-daemon
```

在另一个终端使用同一个 HOME 创建两项工作。下面的命令会把示例写入该 HOME 的默认库，试用时可换成真实标题。

```sh
draft=$(mcb add '准备资料' --ids)
review=$(mcb add '审阅资料' --after "$draft" --ids)
mcb why "$review"
mcb next
mcb done "$draft" --ids | mcb show --stdin
```

先看到“审阅资料”在等“准备资料”。最后一行把**新解锁的编号**交给 `show`。需要撤回完成时用 `mcb undo 完成提交UUID`。提交号在 `mcb done 工作 --json` 的 `commit` 字段中，所有者也可从 `mcb audit` 找回。详见[日常工作与批次](docs/workspace-resident.md)。

## 日历和任务

| 想做什么 | 从这里开始 |
| --- | --- |
| 一起看待处理、可执行和已安排的工作 | `mcb workbench` 或 [`mcb tui`](docs/workspace-desk.md) |
| 先收集，再安排、调整和完成 | [收件箱、日期、时间块与依赖](docs/workspace-resident.md) |
| 从昨天继续、重新打开或撤回完成 | [跨日和重试](docs/workspace-resident.md) |
| 让 Agent 起草，自己调整和采纳 | [MCP 接入](docs/mcp-daily.md) · [共享计划](docs/workspace-desk.md) |
| 使用独立 Markdown 库的月历、大纲和筛选 | [原日历](docs/calendar.md) · [工作项视图](docs/workitems.md) |

[查看 Markdown 工作台和部分采纳的存档截图](docs/gui-daily.md#和-agent-一起审阅计划)。Arch 用户从应用菜单打开 [mcbtodo 桌面工作台](docs/gui-daily.md)。桌面发行文件包含五个程序。Cargo 安装提供终端与服务端组件。macOS 和 Windows 的前台验证范围见[平台矩阵](docs/architecture.md#平台验证范围)。

## 数据位置与设置

默认库在 `~/.mcbtodo/vault/`。0.6.0 支持停写后备份单根，隔离校验并恢复到新目录。换机后重新签发会话与授权。已发布的 0.3.1 只有 Markdown 备份命令，该路径还使用 `~/.mcbtodo/state/`。请先按[对应格式的换机手册](docs/migration.md)保留原件。

- 单根用 `--timezone Asia/Shanghai` 等明确选择显示时区，`mcb workspace head` 查看根和版本，正文修订由 `mcb workspace resource put` 显式接纳。
- 桌面按 `Ctrl+,` 打开[设置](docs/gui-daily.md#打开桌面设置)，用 `Ctrl+F` 查找模型、服务与[范围授权](docs/scope-shell.md#在桌面核对成员授权)。
- Markdown 入口的 `:settings`、`:reload`、`mcb doctor --json` 见[设置](docs/settings.md)和[服务排查](deploy/systemd/README.md)。

## 工作流

日常排期直接使用工作台。在独立的 Markdown 工作区中，需要按条件运行脚本或调用 Agent 时，阅读[工作流的发布、授权、执行与恢复](docs/workflows.md)。关闭 TUI 后，Daemon 仍可处理计时、提醒和工作流。

## 开发

项目跟随最新 stable Rust，允许破坏性变更。新格式只维护一份当前契约，切换时明确可迁移的数据范围。升级前请保留原始副本。

[Vault 格式与 Scope 语义](docs/vault-standard.md)和[工程架构](docs/vault-architecture.md)规定长期目标。源码实现见[单根 SQLite 工作区](docs/workspace-root.md)和[常驻查询与恢复实测](docs/workspace-resident.md)。现有库的目录约定见 [Markdown 文件布局](docs/vault-markdown.md)。

从[贡献指南](CONTRIBUTING.md)启动源码环境。了解一次修改如何抵达各个客户端，见[架构](docs/architecture.md)和 [Meros Runtime 集成](docs/meros-runtime.md)。[产品目标与蓝图](docs/blueprint-review.md)和[设计标准](docs/standards/README.md)单列，安装版行为以对应版本的命令帮助与操作指南为准。

[Apache-2.0](LICENSE) · [第三方材料](docs/third-party-notices.md) · [安全报告](SECURITY.md)
