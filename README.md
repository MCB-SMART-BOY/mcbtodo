<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/logo-light.svg">
    <img src="assets/brand/logo-light.svg" alt="mcbtodo" width="322">
  </picture>
</h1>

**你决定做什么、交给谁、什么算做完。** mcbtodo 把工作、依赖、计划和执行记录放在一个工作区。你可以亲自处理，也可以让 AI Agent 准备材料、提出排期或交回一次执行的结果。审阅时能看到原任务、实际改动和仍未解决的问题。

[试一次委派](docs/human-led-work.md) · [安装与升级](docs/release-0.12.md) · [桌面操作](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md) · [终端操作](docs/tui-daily.md) · [手册目录](docs/README.md) · [English](#english-quick-start)

比如要给读书会发一份通知。你先把「核对活动时间」设成「发出通知」的前置工作，指定原始日程为依据。助手可以交回日程出处和通知草稿。你发现两份日程冲突，就写明原因退回。确认时间无误后，再完成核对工作。此时清单才会提示可以发出通知。**完成前置工作不会自动向外发送任何内容。**

<a id="开始使用"></a>

## 安装当前版本

核心 **0.12.0** 配套 Desktop、Android 和 Rust SDK **0.13.0**。先查[版本配对和备份步骤](docs/release-0.12.md#升级和回退)，再选择[对应架构的安装包](distro/README.md#按平台安装)。核心 0.11.0 的普通 SQLite 库可继续使用。升级后要重新查看待审计划。

| 我想用 | 安装与启动 |
| --- | --- |
| Linux 终端 | 下载[核心](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0)，也可用 `cargo install --locked --version '=0.12.0' mcbtodo`。用 `mcbtodo tui` 打开终端工作台 |
| Linux 桌面 | 安装核心和 [Desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.13.0)，先启动核心服务，再运行 `mcbtodo-desktop` |
| macOS 或 Windows | Windows Desktop MSI 默认自带私有核心。使用便携版或 .app 时把同架构核心放在应用旁。Windows 工作区需使用本地 NTFS 卷 |
| Android | 下载[签名 APK](docs/release-0.12.md#android)，内含本机核心。已有 GPUI 应用请原地更新并保留数据 |

## 试用单根工作区

在 Linux 的 Bash 中运行下面这一段。它只向新建的临时工作区写入两项示例，退出括号后恢复原环境。先用 `why` 看阻塞原因。核过原日程，再执行 `done`，最后一行会列出刚解锁的工作。

```bash
(
  set -euo pipefail
  demo=$(mktemp -d)
  export HOME="$demo" XDG_CONFIG_HOME="$demo/config" XDG_STATE_HOME="$demo/state"
  unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR XDG_RUNTIME_DIR
  printf '演练目录 %s\n' "$demo"
  mcbtodo workspace init 读书会
  check=$(mcbtodo add '核对活动时间' --ids)
  publish=$(mcbtodo add '发出通知' --after "$check" --ids)
  mcbtodo why "$publish"
  mcbtodo next
  mcbtodo done "$check" --ids | mcbtodo show --stdin
)
```

准备长期使用时，在自己的账号下运行 `mcbtodo workspace init 我的工作` 创建默认工作区。已有工作区时跳过建库，用 `mcbtodo workspace head` 确认根和版本。Linux 上运行 `mcbtodo serve` 后，可在另一个终端、桌面或 MCP 客户端继续。已启用 [systemd 用户服务](deploy/systemd/README.md)的账号只需一个服务进程。

## 按 Scope 共享工作区

把一批相关工作归到同一范围（Scope），再按需要选择参与方式。

- **我亲自提问。** 在 Linux Desktop 用 `Ctrl+L` 选本机项目和 Codex 或 OpenCode。查看接收方、目录和随附材料，再发送。程序使用你自己的本机环境和它的权限设置。[本机项目与受限连接](docs/agent-programs.md)
- **请成员提出方案。** 给独立用户授予指定范围内的读取和起草权限。按行选择、检查日期与依赖后再采纳。[从建库到审阅](docs/human-led-work.md)
- **把一项工作交给 Agent。** 给具名成员指派工作。可信宿主保管原票据，用 [MCP 五个工具](docs/mcp-daily.md#allow-run)提供这一项工作的状态、开工、结果、中止和原回执查询。宿主的读写票据仍能做其他修改，不能交给受托 Agent。同一系统账号无法保证隔离。
- **跨设备或跨账号。** 服务默认只开放本机套接字。按[授权与撤权](docs/scope-authorization.md)签发 TLS 会话，远端脚本每条命令带 `--require-remote`。用 `whoami` 核对当前身份和范围。

工具失联时，先保留请求编号。沿用同一身份、工作区和范围查 `workspace receipt`。缺少回执或当前无法查看时，先请有权的人核实，切勿直接重发。[执行记录和恢复](docs/workspace-root.md)

## 日历和任务

| 我要做什么 | 从这里开始 |
| --- | --- |
| 整理收件箱，安排日期、时间块和依赖 | [日常命令](docs/workspace-resident.md) · `mcbtodo workbench` |
| 查看一周安排，核对同一工作分成的几段 | `mcbtodo week --json` · `mcbtodo tui --week` |
| 在不同客户端调整同一份计划，选几行采纳 | [工作区与共享计划](docs/workspace-desk.md) |
| 按原始资料复核一条结论 | [资料、引用与授权](docs/vault-sources.md) |
| 在终端处理指派、执行和复核 | [TUI 操作](docs/tui-daily.md#指派执行和复核) · [CLI 指派](docs/workspace-root.md#指派与实际执行) |

## 数据位置与设置

未选择其他位置时，先从 `~/.mcbtodo/vault/` 查找默认库。`--vault 路径` 显式指定目标。备份、换机和从旧格式迁移前先停止写入，按[迁移手册](docs/migration.md)保留原件并在新目录核验恢复结果。手机与电脑的本机库分别保存。

## 工作流

一次委派要交代目标、范围、输入、验收条件和谁来决定。跨多个 Agent 交接时，可参考 [mcbharness](https://github.com/MCB-SMART-BOY/mcbharness) 组织工作目录和交接记录。工作区继续保留指派与核对依据。单独使用 mcbtodo 时不需要安装它。

已有 Markdown 库可查[日历](docs/calendar.md)、[工作项](docs/workitems.md)、[提醒与工作流](docs/workflows.md)和[转换演练](docs/vault-markdown.md)。这些说明针对独立的 Markdown 入口。

## 从开发树构建

只需检出本仓库，使用最新 stable Rust。Meros 依赖与其他公开包都由 Cargo 按锁文件解析。

```sh
cargo +stable metadata --locked --format-version 1 > /dev/null
cargo +stable build --locked -p mcbtodo
cargo +stable xtask quick
```

## English quick start

Set the goal, choose who may work on it and check the evidence before you mark it done. mcbtodo keeps prerequisites, proposed changes and execution receipts together. A reviewer can return a result with a reason. Approving the result leaves completion to a separate decision.

Pair [core 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0) with [Desktop 0.13.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.13.0). Check `--build-info` on both for IPC 13. Stop all writers and verify your backup before upgrading. A 0.11.0 SQLite workspace opens in place. Review pending plans again. If a reply is lost, look up the original request before considering another write.

On Linux, run `mcbtodo workspace init Work` once for a new workspace, then `mcbtodo serve`. In another terminal, run `mcbtodo add 'Check the meeting date'` and `mcbtodo next`. Use `mcbtodo tui` for the terminal workbench. On macOS and portable Windows builds, place the matching core beside the desktop application. The Windows MSI includes a private core by default. Keep Windows workspaces on local NTFS.

## 开发

[贡献指南](CONTRIBUTING.md) · [工程检查](docs/engineering.md) · [客户端 SDK](docs/client-sdk.md) · [架构与存储](docs/architecture.md) · [Meros 集成](docs/meros-integration.md) · [产品蓝图](docs/blueprint-review.md)

[Apache-2.0](LICENSE) · [第三方材料](docs/third-party-notices.md) · [安全报告](SECURITY.md)
