<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/logo-light.svg">
    <img src="assets/brand/logo-light.svg" alt="mcbtodo" width="322">
  </picture>
</h1>

**mcbtodo 是一个本地优先的工作管理工具。** 它把工作之间的依赖、交给人或 AI Agent 的任务和交回的证据放在一起。你决定验收什么、何时完成，以及下一件事能不能开始。

影展开场前，有人交回了字幕文件。你核过片尾，再决定是否可以试放。下面是终端中的状态变化，省略了日期和编号。

```text
全片试放  [blocked]     等核对字幕
核对字幕  [ready]       先做这一项
全片试放  [ready]       人确认字幕无误
全片试放  [blocked]     发现漏译，撤回上一次完成
```

[亲自试一次](#试一次完成和撤回) · [看关系图实拍](docs/first-project.md#同一库的两次观察) · [已有库升级](docs/compatibility.md#已有工作区) · [图形工作台](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) · [接入 SDK](docs/client-sdk.md) · [全部手册](docs/README.md) · [English](#english-quick-start)

清单能提醒你有两项工作，聊天记录能告诉你 Agent 说了什么。片尾要重做时，哪几项会跟着受阻？在 mcbtodo 里，为后续工作写一次前置条件，清单就能根据**现在的完成状态**回答这个问题。维护这些关系需要花时间。若只想随手记一个互不相关的提醒，一张便签就够了。

<a id="开始使用"></a>

## 安装当前版本

首次试用准备一个核心程序就够了。Linux 用户可从 [0.12.0 发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0) 下载预编译包，按[下载与校验](distro/README.md#按平台安装)核对摘要并把解压出的 `usr/bin` 绝对路径放到当前终端 `PATH` 开头。已有 Rust stable 的用户也可运行 `cargo install --locked --version '=0.12.0' mcbtodo`。

**已有数据请先看[配对和备份](docs/compatibility.md)。** 正在运行的服务、桌面和脚本都要考虑。Linux、macOS、Windows 和 Android 的安装方式见[平台表](distro/README.md#按平台安装)。

<a id="试用单根工作区"></a>

## 试一次完成和撤回

在 Linux Bash 中运行，需要 `mcbtodo --version` 显示 `mcbtodo 0.12.0`，并已安装 `jq`。整段在临时 HOME 新建 SQLite 工作区，无需启动服务、登录或接入模型。示例把人工决定写成了两条命令，运行后保留演练目录。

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

第二次 `next` 应列出「全片试放」。撤回针对**这次完成的提交编号**，工作和历史都保留。末次 `why` 再次显示 `blocked`。如果看到不同的结果，先查版本和演练目录。[逐步做、试一次失败、换到 TUI 或桌面](docs/first-project.md)。

## 按 Scope 共享工作区

假设漏译的片尾需要重校。先约定交回哪份文件、标出哪些时间码、由谁验收。**指派不授予访问权，也不会启动程序。** 要让别人参与，挑出一组可见工作作为范围（Scope），再为对应账号单独授权。

| 你要做的事 | 如何保留决定权 |
| --- | --- |
| 亲自安排试放 | 终端用 [TUI](docs/tui-daily.md#在影展中核对字幕) 操作同一份工作。桌面可[查看依赖和日历](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md) |
| 请 Agent 核对项目材料 | Linux Desktop 本机所有者选项目后，核对目录、程序和材料才发送。客户端沿用本机环境与自身审批。[会话与单次资料问答](docs/agent-programs.md) |
| 让别人先出方案 | [分配范围、起草与逐项采纳](docs/human-led-work.md)。交回结果、审核通过、标记工作完成各自独立 |
| 把一次执行交给工具 | 可信宿主持有具名成员的票据，只提供[单项 MCP 通道](docs/mcp-daily.md#allow-run)。底层票据仍有一般读写权，同一系统账户内没有强制隔离 |
| 请求发出后断线 | [用原请求编号核对](docs/error-contract.md)。在原身份和范围下查回执，查不到也不能据此重发 |

## 日历和任务

[日常命令](docs/workspace-resident.md) · [分段排期](docs/workspace-segments.md) · [多人计划](docs/workspace-desk.md) · [执行与复核](docs/workspace-root.md#指派与实际执行) · [资料引用](docs/vault-sources.md)

## 数据位置与设置

默认位置为 `~/.mcbtodo/vault`，设备可以选择已有根。先确认 `--vault` 指定的路径或设备当前选择。Linux 多个客户端共享[常驻服务](deploy/systemd/README.md)，跨账号或设备按[会话与 TLS](docs/scope-authorization.md#同机跨账号与跨设备)配置。手机独立保存本机工作区。

SQLite 工作的说明可以用 Markdown 写。想让文件本身充当工作库时，请从[独立 Markdown 入门](docs/daily-loop.md)开始，使用另一目录。两者的初始化、撤回与恢复方式不同。

## 工作流

跨 Agent 分工和交接时可选用 [mcbharness](https://github.com/MCB-SMART-BOY/mcbharness)。独立 Markdown 库的[工作流调度](docs/workflows.md)有自己的发布和执行许可。上面的影展例子不需要任何自动化。

## 从开发树构建

在完整检出的仓库根目录运行。Cargo 按锁文件从注册表解析 Meros 依赖。

```sh
cargo +stable build --locked -p mcbtodo --bin mcbtodo
cargo +stable xtask quick
```

## English quick start

mcbtodo tracks prerequisites, assignments and evidence in a local workspace. You decide when a result is good enough to unblock the next task. On Linux, install [core 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0) and jq, then run the Bash example above. The screening goes from blocked to ready and back when you undo the subtitle check. It runs in a temporary home directory, without an account or model.

[Check the matching client and back up first](docs/compatibility.md) before upgrading an existing workspace. For a lost reply, keep the original request ID and look up its receipt before deciding what to do next.

## 开发

[贡献与复现](CONTRIBUTING.md) · [18 个 Rust 包](docs/naming.md#cargo-packages) · [工程检查](docs/engineering.md) · [架构与存储](docs/architecture.md) · [Meros 集成](docs/meros-integration.md) · [设计方向](docs/blueprint-review.md)

[Apache-2.0](LICENSE) · [第三方材料](docs/third-party-notices.md) · [安全报告](SECURITY.md)
