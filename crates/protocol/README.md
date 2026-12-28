# mcbtodo-protocol · 识别工作区请求和回复

`wire` 定义封包与工作区契约，`workspace` 处理类型化请求和回复。连接时核对版本和完整契约。独立的 Worker 消息与工作区命令用途不同，外部客户端应使用 SDK。

如果命令已经送出，却没能读到有效回执，保留原始身份、范围和请求编号。即使本机有可打开的库，也不能自动转成本地写入。下例专门检查这条规则。

在 Linux 完整检出的 [mcbtodo v0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-protocol --lib unknown_is_never_local_retry
```

[写入状态、原因和恢复](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/docs/error-contract.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/crates/protocol/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.13.0)
