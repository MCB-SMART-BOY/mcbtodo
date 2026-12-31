# mcbtodo-local · 在核心内部处理离线 Markdown 操作

`markdown_local::LocalMarkdown` 接收已选定的根和时区，提供快照、工作项修改以及已审排期提交。终端还会使用这里的提案和保存视图功能。应用开发者通过 SDK 连接宿主，无需把本包编入客户端。

用户审核后到真正落盘前，文件可能已被外部编辑。下面的例子验证排期成功时只更新一次投影，有并发修改时保留外部编辑。遇到冲突应重新读取和审阅。

在 Linux 完整检出的 [mcbtodo v0.12.5](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.5) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-local --lib approved_time_block_updates_the_projection_once_and_rejects_concurrent_edits
```

[从预览到写入](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.5/docs/vault-plans.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.5/crates/local/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.17.1)
