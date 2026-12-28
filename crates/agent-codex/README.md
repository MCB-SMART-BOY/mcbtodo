# mcbtodo-agent-codex · 工作流中的单次 Codex 调用

本包用于 Linux 工作流节点。`run_turn` 通过标准输入输出与 app-server 交互，`TurnAction::Structured` 要求结构化结果，`Interrupt` 用于中断。若要在桌面选项目并延续会话，请使用 mcbtodo-client 的工作台接口。

调用方负责选择程序、准备隔离的 `/scratch` 与 `/scratch/.codex`、提供非阻塞流，并在取消或超时时终止和回收进程。下例验证能力不匹配时甚至不会启动程序。

在 Linux 完整检出的 [mcbtodo v0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-agent-codex --lib capability_mismatch_is_rejected_before_launch
```

[工作流的 Codex 适配](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/docs/agent-adapter.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/crates/agent-codex/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.13.0)
