# 在 Workflow 中调用 Agent

<a name="workflow-agent-adapter"></a>

如果希望外部助手读取今日工作或提交计划草稿，使用[日常 MCP](mcp-daily.md)。本页处理另一个方向，即已发布的 Workflow 在某个节点调用本地 Agent。工作流示例和执行命令见[工作流指南](workflows.md)。

Linux Daemon 认领一次执行尝试并保留预算，Worker 根据当前授权调用指定提供方。提供方只收到节点绑定的输入。宿主验证返回值，Daemon 核对运行、步骤和尝试身份后才提交结果。适配器实现共用 [AgentProvider](../crates/ports/src/lib.rs)。

<a name="authorization"></a>

## 授权一个发布版本

在 `~/.config/mcbtodo/agents.toml` 中为具体能力和发布版本分配提供方。以下示例使用用户自己的 Unix socket。把示例摘要换成 `mcbtodo workflow publish` 返回的完整小写 SHA-256。

```toml
timeout_seconds = 30
max_output_bytes = 4096

[providers]
unix_socket = "state/agent.sock"

[[allow]]
capability = "analyze_test_failure"
revision = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
provider = "unix_socket"
```

- [策略解析器](../crates/platform/src/agent_policy.rs)接受最多 64 KiB 的 UTF-8 TOML。能力名长度 1 至 96，以 ASCII 字母开头，后续可用字母、数字、下划线和连字符。重复授权、未知字段、未配置的提供方都会使策略无效。
- [Worker](../crates/execution/src/agent.rs)每次调用前重新检查授权。删除授权影响后续调用。发布版本变化后须明确授权新摘要。没有匹配项就拒绝，提供方失败后不会换路重试。
- `unix_socket` 和 `codex` 的套接字路径相对于 `~/.mcbtodo/`。`stdio_plugin` 的程序路径相对于用户主目录 `~/`。配置目录和文件应由用户控制，策略文件建议 `0600`。本机 socket 检查路径与对端用户身份。多个提供方并用时为每条授权显式填写 `provider`，避免切换默认值时重定向已有授权。
- 用 `mcbtodo doctor --json` 检查 `agent_policy` 和 `agent_codex`。静态检查通过后，仍需验证真实握手、模型连通性和输出契约。[工作区恢复](migration.md)把 `agents.toml`、`codex.toml` 放在 `~/.mcbtodo/state/restore-review/`。核对可执行路径、端点、指令与每项许可后，在新设备单独配置。

<a name="socket-protocol"></a>

## Unix 套接字协议

[Unix 适配器](../crates/execution/src/unix_agent.rs)每次连接处理一组请求和响应。各帧先写 4 字节无符号大端长度，再写 1 至 16,384 字节 UTF-8 JSON。下方仅展示载荷，每个对象各占一帧。

```json
{"schema":"mcbtodo.agent/v1","capability":"analyze_test_failure","inputs":{"summary":"Integration test timed out"}}
```

```json
{"schema":"mcbtodo.agent/v1","outputs":{"title":"Review integration timeout"}}
```

输出字段应与编译后的节点声明逐一对应，值限布尔、带符号 64 位整数和字符串。拒绝重复字段、多余输出、缺项或类型错误。协议没有直接操作 Vault 的消息。若提供方调用外部服务，应只绑定允许发送的数据，并在连接断开后停止执行。

<a name="per-run-limits"></a>

## 每次运行的调用预算

| 限制 | 生效位置 |
| --- | --- |
| 每次运行的所有 Agent 节点共用 4 次尝试、累计 60 秒 | [SQLite 预算账本](../crates/storage-sqlite/src/agent_budget_store.rs)在同一事务中认领并预留剩余时间，认领回滚不扣费。授权被拒也消耗已认领的次数 |
| `timeout_seconds` 默认 30，可配 1 至 120 | 取配置值与剩余运行预算中更短的期限。连接、发送和接收合计受限 |
| 可选 `max_output_bytes` 最小 2 | 限制规范化的 `outputs` 对象紧凑 JSON 的字节数。传输帧另有限制 |

成功提交步骤时一并返还未使用的时间。Worker 在结果落盘前失联可能保留全部预留时间。已发送后的超时、无效响应、输出超限或断线可能形成 `outcome_unknown`。核查原始调用与外部效果，按[工作流处置说明](workflows.md)记录结论。旧尝试不能在重启后补交结果。[预算测试](../apps/mcbtodo-daemon/src/agent_budget_tests.rs)覆盖授权拒绝、取消、重启及历史账目缺失。

## Codex app-server

在 `[providers]` 中添加 `codex = "state/codex-model.sock"`，将所选授权的 `provider` 设为 `"codex"`。同用户模型服务监听该 Unix socket。Worker 通过 [Linux 启动器](../crates/execution/src/codex_host.rs)与[协议客户端](../crates/agent-codex/src/lib.rs)创建临时只读线程。需要可用的 Bubblewrap、Bash 和受保护的本机可执行文件。

在 `~/.config/mcbtodo/codex.toml` 配置一个能力和输出结构，示例路径替换为实际安装位置。

```toml
executable = "/home/user/.local/bin/codex"
capability = "analyze_test_failure"
instructions = "Summarize the supplied failure as a short actionable title."

[outputs]
title = "string"
```

使用 `cargo xtask codex-probe --codex "$codex"` 验证指定二进制的协议和取消行为。再传 `--bin-dir` 指向只含 `mcbtodo` 的受保护目录，可以运行[离线测试程序](../xtask/src/codex_probe.rs)。该程序使用本地固定响应，实际模型可用性仍需独立确认。Codex 中继要求 Bubblewrap 支持 `--ro-bind-fd`。核心与 Codex 的路径及其祖先目录必须受保护，不能从全局可写的 `/tmp` 启动这项演练。

<a name="stdio-agent-plugin"></a>

## 标准输入输出插件

安装到 `~/bin/my-agent` 后，在 `[providers]` 下填写 `stdio_plugin = "bin/my-agent"`，并把要路由的授权指向 `"stdio_plugin"`。安装原生程序时确保路径及祖先目录受保护。Linux Worker 通过[插件执行器](../crates/execution/src/plugin_agent.rs)在隔离环境启动一次性进程。标准输出只用于协议，插件应在返回结果后按时成功退出。

[自制 Agent 示例](agent-workflow-bridge.md)用一份 Rust 程序演示终端交互、工作台文字问答和独立授权的离线工作流插件。

[mcbtodo-plugin](../crates/plugin/src/lib.rs)当前要求 `PROTOCOL_VERSION = 1`，每帧上限 16 KiB。帧长度与上面的 Unix 适配器相同，交换顺序是 `hello` → `ready` → `execute` → `result`。宿主检查版本与能力后才发送输入。取消由宿主终止进程，发送执行消息后失去响应仍要核查结果。

## 验证适配器

```sh
cargo build --locked -p mcbtodo --bin mcbtodo
cargo test --locked -p mcbtodo-plugin -p mcbtodo-agent-codex
cargo test --locked -p mcbtodo-execution agent
cargo test --locked -p mcbtodo-daemon agent_budget
```

[完整历史协议说明](archive/agent-adapter.md)保留逐帧示例、隔离条件、配置交互、协议探测与故障注入的原始记录。

<a name="shared-policy-validation"></a><a name="protocol-probe"></a><a name="offline-workflow-acceptance"></a>

[按原章节标题查阅历史全文](archive/agent-adapter.md) · [工程历史目录](archive/README.md)
