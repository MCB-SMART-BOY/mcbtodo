# mcbtodo-worker · 执行服务交来的一次尝试

服务复用核心程序创建子进程。这里的 `run` 接收准备和执行消息，把脚本或 Agent 节点的结果传回监督者。无需安装独立 Worker。请从服务和已授权的工作流启动，不要直接调用内部进程入口。

子进程如果在开始后退出，外部效果可能已经发生。此时应记录结果未明，由人核对。下例在监督它的服务库中验证重启后仍不会重放这次尝试。

在 Linux 完整检出的 [mcbtodo v0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-daemon --lib worker_crash_after_start_becomes_unknown_and_is_not_replayed_after_runtime_restart
```

[追踪尝试和执行回执](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/docs/workflows.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/apps/mcbtodo-worker/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.13.0)
