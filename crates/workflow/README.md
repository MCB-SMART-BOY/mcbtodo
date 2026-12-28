# mcbtodo-workflow · 发布前用样本走一遍工作流

从 `parse_definition` 读节点和边，通过 `compile` 检查脚本来源与端口类型。用 `parse_fixture` 和 `simulate` 代入已知结果，检查失败、跳过和汇合分支有没有走到预期节点。真实执行另需发布版本与能力授权。

比如一次执行在汇合前中断，恢复后能否绕过失败的前置？下例从已记录的结果恢复，检查仍受阻的前置会阻止汇合。

在 Linux 完整检出的 [mcbtodo v0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-workflow --lib resumed_join_still_blocks_on_a_persisted_blocked_predecessor
```

[从样本到发布与执行](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/docs/workflows.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/crates/workflow/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.13.0)
