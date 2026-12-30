# mcbtodo-daemon · 由 Linux 服务持有工作区

需要多个客户端同时读取和提交时，运行核心程序的 `mcbtodo serve`。用同一个核心和工作区连接。这个 crate 为该入口提供服务实现，不会另装名为 mcbtodo-daemon 的可执行文件。

连接端可能在握手阶段退出，也可能在提交后丢失应答。前一种情况不得派发业务命令，后一种要查原请求。下例验证未完成握手的连接不会派发命令或中止服务。

在 Linux 完整检出的 [mcbtodo v0.12.4](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.4) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-daemon --lib disconnect_during_handshake_never_dispatches_or_stops_the_service
```

[服务启动和客户端连接](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/docs/workspace-resident.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.4/apps/mcbtodo-daemon/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.17.0)
