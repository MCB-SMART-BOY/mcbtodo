# mcbtodo-domain · 计算前置条件和可执行状态

“核对字幕”还没做完时，“全片试放”应该继续等待。`TaskGraph` 根据工作的状态和未满足的前置条件计算接下来可以做什么。取消、完成和仍待处理是不同状态。

批量调整关系时先用 `plan_dependency_changes` 预检。发现环时沿 `GraphError` 给出的实际闭环核对前置，环外受阻的工作无需因此删除。调用方还要负责授权、检查版本并把决定写入工作区。下例验证只有待处理且满足前置的工作才可开始。

在 Linux 完整检出的 [mcbtodo v0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-domain --lib actionable_depends_on_both_status_and_unmet_prerequisites
```

[工作、范围和执行](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/docs/workspace-root.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/crates/domain/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.13.0)
