# mcbtodo-agent-codex · Codex 会话和工作流调用

## 桌面会话

`app_server` 对照 [Codex TUI 0.180.0](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/tui/src/app_server_session.rs) 实现初始化、按线程和轮次路由、实时增量、工具确认和历史核对。工具批准只适用于原请求。收到匹配的撤销通知后，尚未执行的批准失效。中断请求的回执和匹配轮次的结束状态共同确认停止。

宿主负责启动程序、选择受权的目录和模型、管理连接的生命周期。再次连接时只核对指定轮次的历史，不重发原问题。桌面可以同时保有不同会话的独立连接。

## 工作流

Linux 工作流节点使用单次调用。`run_turn` 通过标准输入输出与 app-server 交互，`TurnAction::Structured` 要求结构化结果，`Interrupt` 用于中断。若要在桌面选项目并延续会话，请使用 mcbtodo-client 的工作台接口。

调用方负责选择程序、准备隔离的 `/scratch` 与 `/scratch/.codex`、提供非阻塞流，并在取消或超时时终止和回收进程。下例验证能力不匹配时甚至不会启动程序。

在 Linux 完整检出的 [mcbtodo v0.12.3](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.3) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-agent-codex --lib capability_mismatch_is_rejected_before_launch
```

[工作流的 Codex 适配](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.3/docs/agent-adapter.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.3/crates/agent-codex/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.16.0)
