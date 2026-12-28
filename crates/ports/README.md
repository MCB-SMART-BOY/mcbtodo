# mcbtodo-ports · 为替换执行提供方约定输入与结果

需要接入新的执行程序时，先看 `AgentProvider` 接收的 `AgentRequest` 和 `AgentExecutionContext`，再按 `AgentResult` 返回命名输出。实现要响应取消，遵守调用方给出的预算。操作系统连接、工作区授权和数据库各由对应宿主提供。

例如，布尔值 `true` 与字符串 `"true"` 代表不同的结果。下例验证标量类型保持不变，有歧义的 JSON 不能通过。

在 Linux 完整检出的 [mcbtodo v0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-ports --lib outputs_preserve_scalar_types_and_reject_ambiguous_json
```

[在工作流中接入提供方](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/docs/agent-adapter.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/crates/ports/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.13.0)
