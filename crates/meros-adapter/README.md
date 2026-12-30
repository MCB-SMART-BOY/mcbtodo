# mcbtodo-meros-adapter · 查询依赖图，验证增量更新

需要回答“这次修改会影响哪些后续工作”时，`GraphData::direct_dependencies` 给出直接前置，`transitive_dependents` 沿相反方向找受影响项。导入只读投影时保留业务标识。检查环路请核对实际闭环，别把所有受阻项都当成环中成员。

增量输入必须基于当前视图。下例让不合法的一批更新失败，检查上一个已提交视图仍可读取。要改变真正的工作，向工作区提交经过授权的决定。

在 Linux 完整检出的 [mcbtodo v0.12.4](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.4) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-meros-adapter --lib malformed_batches_do_not_change_the_committed_view
```

[Meros 图和只读投影](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/docs/meros-integration.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.4/crates/meros-adapter/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.17.0)
