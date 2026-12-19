# mcbtodo

在终端里安排一天，用 Markdown 记录说明。`mcb today` 查看今天，`mcb next` 找到现在能开始的工作，`mcb why` 解释一件事卡在哪里。完成前置任务时，mcbtodo 会列出刚刚解锁的工作。

[文档目录](docs/README.md) · [安装与升级](distro/README.md) · [日常操作](docs/daily-loop.md) · [数据恢复](docs/recovery-daily.md) · [设计书](docs/design.md)

## 试用单根工作区

0.3.1 的 Linux CLI、TUI、GUI 和 MCP 共用一个 SQLite 工作区。可以在工作台安排一天，从根或任一子范围进入独立会话，还可以跨客户端拟定、调整、部分采纳和撤回计划。用 `cargo xtask smoke resident` 运行隔离的两日演练，或跟着[建库示例](examples/README.md)亲自试用。首次创建空的默认库用 `mcb workspace init 我的工作`。在该账户下启动同一次构建的 `mcbtodo-daemon`，之后 `mcb today`、`mcb next` 和 `mcb calendar` 就会共享同一份状态。

根 Scope 管理工作、关系和文档。说明可以关联多项工作，工作也可以没有说明。旧库不会自动转换。当前 SQLite 契约与前一轮实验库不通用。启动 Daemon 后，用 `mcb tui --chat` 或 `mcbtodo-gui --chat` 进入会话。按 `Ctrl+S` 切换范围，`Ctrl+P` 打开共享计划。查看[从空库到跨客户端交接](docs/workspace-desk.md)和 [MCP 接入方式](docs/mcp-daily.md)。`mcb shell` 打开同一个范围的命令会话。`/whoami` 显示当前 User，`/agent` 选择本机输入程序，`/ask` 显式提问。独立行动的 Agent 可用自己的 User 经 CLI 或 MCP 参与。见[会话、授权和撤权演练](docs/scope-shell.md)。旧备份、工作流与提醒等功能尚未迁到单根。

## 开始使用

Arch 用户安装 `mcbtodo` 后可从应用菜单启动。首次打开时确认创建 SQLite 工作区，已有 Markdown 文件会保留。桌面入口需要 systemd 用户会话和可用的图形驱动。使用纯终端或服务器时，选下面的 Linux 归档或 Cargo 安装。

完整工作台支持 Linux x86_64 和 AArch64。可选 [Linux 发行包](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.3.1)、[Arch Linux AUR](https://aur.archlinux.org/packages/mcbtodo)，或用最新 stable Rust 和 C 编译工具链安装。

```sh
cargo install --locked mcbtodo@0.3.1 mcbtodo-daemon@0.3.1 mcbtodo-worker@0.3.1
```

已有工作区请先读[升级说明](docs/release-0.3.md)。保持 CLI、Daemon 和 Worker 同版。`mcb` 与 `mcbtodo` 是同一个命令行程序的两个入口。

从源码构建时，Cargo 从 crates.io 获取 Meros，包含 `meros 0.3.1` 和 `meros-dag 0.1.0`。见[开发准备](CONTRIBUTING.md)和[依赖图接口变更](docs/meros-integration.md)。上面的安装命令使用已发布版本。

以下以 Markdown 路径为例。第一次使用，打开一个终端初始化默认工作区并让服务在前台运行。已启用 [systemd 用户服务](deploy/systemd/README.md)时，跳过手动启动。

```sh
mcb init
mcbtodo-daemon
```

在另一个终端创建两项工作。下面的命令会把示例写入自己的默认库，试用时可换成真实标题。

```sh
draft=$(mcb add '准备资料' --ids)
review=$(mcb add '审阅资料' --after "$draft" --ids)
mcb why "$review"
mcb next
mcb done "$draft" --ids | mcb show --stdin
```

先看到“审阅资料”在等“准备资料”。最后一行把**新解锁的编号**交给 `show`，显示“审阅资料”的详情。误操作时先看 `mcb undo "$draft" --preview`，确认后去掉 `--preview`。详见[批量完成与管道](docs/complete-pipelines.md)。

## 日历和任务

| 想做什么 | 从这里开始 |
| --- | --- |
| 一起看待整理、可执行和已安排的工作 | `mcb workbench` 或 [`mcb tui --workbench`](docs/tui-daily.md) |
| 先收集，稍后再决定日期 | [`mcb inbox`、`mcb add`](docs/daily-loop.md) |
| 设置期限、安排时段、移动或取消排期 | [截止与排期](docs/daily-loop.md) · [日历、空闲与重复任务](docs/calendar.md) |
| 找回昨天没做完的事、改依赖、重新打开 | [`mcb review` 与跨日整理](docs/resume.md) |
| 让 Agent 草拟今天的安排，自己调整和采纳 | [MCP 接入](docs/mcp-daily.md) · [共享计划](docs/day-plans.md) |
| 在终端查看层级、依赖和视图 | [TUI 入门](docs/tui-daily.md) · [进阶操作](docs/workitems.md) |

[查看工作台和部分采纳的实机截图](docs/gui-daily.md#和-agent-一起审阅计划)。Arch 用户从应用菜单打开 [mcbtodo 桌面工作台](docs/gui-daily.md)。GitHub 的 Linux 二进制包和 Cargo 安装保留终端与服务端组件。macOS 和 Windows 的前台验证范围见[平台矩阵](docs/architecture.md#平台验证范围)。

## 数据位置与设置

默认库在 `~/.mcbtodo/vault/`。Markdown 路径的计划、撤回、计时和工作流还用到 `~/.mcbtodo/state/`。换机前先[备份并试恢复](docs/migration.md)。0.3.1 的 `mcb backup --verify 备份目录` 会做一次隔离恢复。新环境默认暂停自动化，核对后再启用。使用 0.2.3 时，请按[旧版范围](docs/release-0.2.md)另存计划、撤回和个性化设置。单根 SQLite 工作区尚未接入该备份命令。

- 日期不对时先检查时区，默认是 UTC。用 TUI 的 `:settings` 修改，见[配置与键位](docs/settings.md)。
- 用编辑器或同步软件改文件时保持默认开放编辑模式。未看到修改时用 `:reload` 重新核对。[外部编辑与存储](docs/storage-and-sync.md)
- 连不上服务时运行 `mcb doctor --json`，再按[服务排查指南](deploy/systemd/README.md)定位。指定 `--vault` 不会把后台服务切换到另一个库。

## 工作流

日常排期直接使用工作台。需要按条件运行脚本或调用 Agent 时，阅读[工作流的发布、授权、执行与恢复](docs/workflows.md)。关闭 TUI 后，Daemon 仍可处理计时、提醒和工作流。

## 开发

项目跟随最新 stable Rust，允许破坏性变更。新格式只维护一份当前契约，切换时明确可迁移的数据范围。升级前请保留原始副本。

[Vault 格式与 Scope 语义](docs/vault-standard.md)和[工程架构](docs/vault-architecture.md)规定长期目标。源码实现见[单根 SQLite 工作区](docs/workspace-root.md)和[常驻查询与恢复实测](docs/workspace-resident.md)。现有库的目录约定见 [Markdown 文件布局](docs/vault-markdown.md)。

从[贡献指南](CONTRIBUTING.md)启动源码环境。了解一次修改如何抵达各个客户端，见[架构](docs/architecture.md)和 [Meros Runtime 集成](docs/meros-runtime.md)。[产品目标与蓝图](docs/blueprint-review.md)和[设计标准](docs/standards/README.md)单列，安装版行为以对应版本的命令帮助与操作指南为准。

[Apache-2.0](LICENSE) · [第三方材料](docs/third-party-notices.md) · [安全报告](SECURITY.md)
