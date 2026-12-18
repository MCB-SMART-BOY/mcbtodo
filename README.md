# mcbtodo

用 Markdown 记录工作，在终端里安排一天。`mcb today` 查看今天，`mcb next` 找到现在能开始的工作，`mcb why` 解释一件事卡在哪里。完成前置任务时，mcbtodo 会列出刚刚解锁的工作。

[文档目录](docs/README.md) · [安装与升级](distro/README.md) · [日常操作](docs/daily-loop.md) · [数据恢复](docs/recovery-daily.md) · [设计书](docs/design.md)

## 开始使用

完整工作台支持 Linux x86_64 和 AArch64。可选 [Linux 发行包](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.2.3)、[Arch Linux AUR](https://aur.archlinux.org/packages/mcbtodo)，或用最新 stable Rust 和 C 编译工具链安装。

```sh
cargo install --locked mcbtodo@0.2.3 mcbtodo-daemon@0.2.3 mcbtodo-worker@0.2.3
```

已有工作区请先读[升级说明](docs/release-0.2.md)。保持 CLI、Daemon 和 Worker 同版。`mcb` 与 `mcbtodo` 是同一个命令行程序的两个入口。

第一次使用，打开一个终端初始化默认工作区并让服务在前台运行。已启用 [systemd 用户服务](deploy/systemd/README.md)时，跳过手动启动。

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

[查看工作台和部分采纳的实机截图](docs/gui-daily.md#和-agent-一起审阅计划)。Linux [桌面预览](docs/gui-daily.md)从独立的 `gui/` 源码工程运行，发行包只提供终端程序和后台进程。macOS 和 Windows 的前台验证范围见[平台矩阵](docs/architecture.md#平台验证范围)。

## 数据位置与设置

默认 Markdown 库在 `~/.mcbtodo/vault/`。计时、工作流等状态另存于 `~/.mcbtodo/state/`。换机器前请先[备份并试恢复](docs/migration.md)。只复制 Markdown 会遗漏运行状态。内置备份也有[范围限制](docs/storage-and-sync.md)，请另存需要的日计划、撤回记录、键位、视图与 Codex 配置。

- 日期不对时先检查时区，默认是 UTC。用 TUI 的 `:settings` 修改，见[配置与键位](docs/settings.md)。
- 用编辑器或同步软件改文件时保持默认开放编辑模式。未看到修改时用 `:reload` 重新核对。[外部编辑与存储](docs/storage-and-sync.md)
- 连不上服务时运行 `mcb doctor --json`，再按[服务排查指南](deploy/systemd/README.md)定位。指定 `--vault` 不会把后台服务切换到另一个库。

## 工作流

日常排期直接使用工作台。需要按条件运行脚本或调用 Agent 时，阅读[工作流的发布、授权、执行与恢复](docs/workflows.md)。关闭 TUI 后，Daemon 仍可处理计时、提醒和工作流。

## 开发

从[贡献指南](CONTRIBUTING.md)启动源码环境。了解一次修改如何抵达各个客户端，见[架构](docs/architecture.md)和 [Meros Runtime 集成](docs/meros-runtime.md)。[产品目标与蓝图](docs/blueprint-review.md)和[设计标准](docs/standards/README.md)单列，安装版行为以对应版本的命令帮助与操作指南为准。

[Apache-2.0](LICENSE) · [第三方材料](docs/third-party-notices.md) · [安全报告](SECURITY.md)
