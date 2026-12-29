# mcbtodo-worker · 执行服务交来的一次尝试

服务复用核心程序创建子进程。这里的 `run` 接收准备和执行消息，把脚本或 Agent 节点的结果传回监督者。无需安装独立 Worker。请从服务和已授权的工作流启动，不要直接调用内部进程入口。

子进程如果在开始后退出，外部效果可能已经发生。此时应记录结果未明，由人核对。下例在监督它的服务库中验证重启后仍不会重放这次尝试。

在 Linux 完整检出的 [mcbtodo v0.12.2](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.2) 仓库根目录执行。测试需要 `/usr/bin/bash`、`/usr/bin/bwrap` 和可用的非特权用户命名空间。先编译真实的核心程序，测试会从同一构建目录找到它。自定义构建目录时，显式将 `MCBTODO_TEST_CORE` 设为刚生成的可执行文件绝对路径。

```sh
cargo +stable build --locked -p mcbtodo --bin mcbtodo
cargo +stable test --locked -p mcbtodo-daemon --lib worker_crash_after_start_becomes_unknown_and_is_not_replayed_after_runtime_restart
```

应有一个用例通过。若提示找不到 Worker，检查第一条命令是否成功，确认两次命令的构建目录和配置相同。

[追踪尝试和执行回执](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/workflows.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.2/apps/mcbtodo-worker/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.15.0)
