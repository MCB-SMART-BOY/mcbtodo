# WorkItem 迁移输入与预期

能加载的文件也可能在迁移预览时发现冲突。反过来，旧版无法表示的周期规则现在可以保留。以下测试只预览 Markdown 文档间的转换，不改写原库，也不创建 SQLite 工作区。

在完整 Git 检出的根目录用 [Rust stable](../../../CONTRIBUTING.md#在本地运行) 运行。测试把每个 `vault/` 复制到独立临时目录，无需启动服务。

```sh
cargo test --locked -p mcbtodo-application --test workspace_contracts mixed_input_collision_and_recurrence_have_distinct_migration_outcomes -- --exact
```

应看到 `1 passed`。这一项[集成测试](../../../crates/application/tests/workspace_contracts.rs)同时核对四个输入。

| 输入 | 当前预期 |
| --- | --- |
| [5 份 Task、4 份 WorkUnit 与原生 WorkItem 混排](vault/) | 预览报告 `unsupported_work_item_layout`，禁止整体切换 |
| [目标被另一 UUID 占用](conflicts/target-path-collision/README.md) | 预览标记 `target_path_occupied`，即使两个对象的 UUID 不相同 |
| [每周周期任务](conflicts/unmappable-recurrence/README.md) | 允许映射，保留起止日期、每周一次的频率、夏令时缺口跳过与折叠时选择较早时刻的规则 |
| [前置工作缺失](conflicts/missing-dependency/README.md) | 加载失败，不能继续做迁移预览 |

若结果不符，先核对失败用例的子目录与 [当前迁移规则](../../../docs/migration.md#判断能否迁移)。目录名沿用早期版本，尤其不要根据 `unmappable-recurrence` 推断今天仍应拒绝。保留原样本，在新的临时副本里复核。

[初始清单](manifest.json)、[投影](projection.json)与[基线记录](evidence/baseline.log)按旧版本保留。最初的工作流、提案、显式迁移、跨版本回放和比较方式见[固定提交](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/tests/fixtures/workitem-phase1)。当前跨进程验收见[工程手册](../../../docs/engineering.md)。
