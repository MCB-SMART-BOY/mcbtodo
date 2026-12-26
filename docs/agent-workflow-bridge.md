# 让自己的程序接入终端、工作台和工作流

[local_brief.rs](../crates/plugin/examples/local_brief.rs) 是一个离线规则型 Agent。它提取第一行以 `- [ ] ` 开头的待办，找不到时取第一行非空文字。最多保留 60 个字符，超出部分用省略号表示。换掉 `brief` 函数即可复用三个入口。示例不需要账号、模型或网络。

| 用途 | 程序参数 | 数据约定 |
|---|---|---|
| 打开交互终端，由人连续操作 | `--tui` | 每行一轮，输入 `/exit` 结束 |
| 在工作台会话接收问题 | `--text` | 从 stdin 读 UTF-8 到 EOF，向 stdout 返回纯文字并退出 |
| Markdown 工作流调用 | 无参数 | 只处理一次 [stdio 插件握手和执行](agent-adapter.md#stdio-agent-plugin)，接收字符串 `text`，返回字符串 `title` |

## 构建和试用

在 Linux 的 mcbtodo 源码目录执行。工作流沙箱只提供有限的运行库，因此这里构建静态可执行文件。下面用 Bash 和 jq 定位编译产物。

```bash
cargo test --locked -p mcbtodo-plugin --example local_brief
cargo rustc --locked --release -p mcbtodo-plugin --example local_brief -- -C target-feature=+crt-static
target_dir="$(cargo metadata --no-deps --format-version 1 | jq -er .target_directory)"
agent="$target_dir/release/examples/local_brief"
printf '会议\n- [x] 整理记录\n- [ ] 校对报告\n' | "$agent" --text
"$agent" --tui
```

第一条试用会输出「校对报告」。在第二条输入一行试试看，再输入 `/exit`。在安装前核对目标文件，避免替换已有程序。

```bash
umask 077
mkdir -p "$HOME/.mcbtodo/bin"
install -m 700 "$agent" "$HOME/.mcbtodo/bin/local-brief"
```

## 用在单根工作台

将以下两个独立配置合并到 `~/.config/mcbtodo/shell-agents.toml`，把两处 `/home/you` 替换成自己的绝对主目录。程序路径和启动参数都由本机用户指定。

```toml
[agents.brief]
program = "/home/you/.mcbtodo/bin/local-brief"
protocol = "text"
args = ["--text"]

[agents.brief-tui]
program = "/home/you/.mcbtodo/bin/local-brief"
protocol = "tui"
args = ["--tui"]
```

- 在终端运行 `mcbtodo agent-tui brief-tui` 进入交互程序。
- 在 [Scope Shell](scope-shell.md)、工作台 TUI 或 Desktop 的会话页依次输入 `/agent brief` 和 `/ask - [ ] 校对报告`，检查回复。输入 `/agent local` 回到本地输入。
- 要交给工作台处理草稿，参考 [JSON 协议示例](../crates/client/examples/scope_due.rs)。交互终端的屏幕内容不充当工作流结果。

## 用在 Markdown 工作流

此节使用单独的 `agents.toml` 授权。仅在已经初始化的 Markdown 测试库和正在运行的 `mcbtodo serve` 上演练，勿在已有单根工作区重新初始化。可参考[工作流指南](workflows.md)。这一步可以独立完成，无需上面的 `shell-agents.toml`。

将以下内容保存为 `brief.yaml`。

```yaml
schema: mcbtodo.workflow/v1
id: local-brief
name: 提炼待办
entry: agent
capabilities:
  - {kind: agent.invoke, scope: local_brief}
nodes:
  agent:
    kind: agent
    capability: local_brief
    inputs: {text: string}
    outputs: {title: string}
  review: {kind: approval}
  report: {kind: action, action: report.create}
  rejected: {kind: action, action: report.create}
edges:
  - {from: agent, to: review}
  - {from: review, to: report, when: approved}
  - {from: review, to: rejected, when: rejected}
bindings:
  - {from: {node: agent, port: title}, to: {node: report, port: summary}}
literals:
  - {to: {node: agent, port: text}, value: "会议\n- [x] 整理记录\n- [ ] 校对报告"}
  - {to: {node: rejected, port: summary}, value: "已退回"}
```

```bash
mcbtodo workflow validate brief.yaml
revision="$(mcbtodo workflow publish brief.yaml)"
printf '%s\n' "$revision"
```

核对发布内容，将下表合并到 `~/.config/mcbtodo/agents.toml`。已有 `[providers]` 表时只补相应键。检查现有默认提供方和未指定提供方的授权，避免改变它们的路由。将占位符替换为刚才输出的完整摘要。工作流插件路径相对于用户主目录，`.mcbtodo/bin/local-brief` 指向上面安装的文件。程序和规范化路径上的目录均须由用户或 root 控制，组和其他用户都不能写。

```toml
[providers]
stdio_plugin = ".mcbtodo/bin/local-brief"

[[allow]]
capability = "local_brief"
revision = "替换为本次发布摘要"
provider = "stdio_plugin"
```

```bash
run="$(mcbtodo workflow run "$revision" | jq -er .id)"
mcbtodo workflow inspect "$run"
mcbtodo workflow trace "$run" 0
```

等到状态变为 `waiting`，核对第 0 步的 `outputs.title` 是否为「校对报告」，再按[审批流程](workflows.md#查看通知和审批)决定通过或退回。修改图并重新发布后要重新核对摘要和授权。遇到 `outcome_unknown` 先检查实际结果，避免重复执行。

**如何选择工作流提供方** 这份插件在 [Worker 沙箱](../crates/execution/src/sandbox.rs) 内直接调用自己的 Rust 函数。它看不到宿主 HOME、其他已安装的 CLI 或网络。需要登录和联网的工具可保留交互入口。确实需要自动运行时，可独立实现并授权[同用户 Unix socket 服务](agent-adapter.md#socket-protocol)，在服务端限制允许的能力、输入和输出，并在断连时停止处理。
