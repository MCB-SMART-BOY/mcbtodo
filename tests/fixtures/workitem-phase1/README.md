# WorkItem 迁移输入与预期

运行 `cargo test --locked -p mcbtodo-application --test workspace_contracts`。测试在临时副本读取 [混合库](vault/) 与 [冲突输入](conflicts/)，固定以下独立预期。

| 输入 | 当前预期 |
| --- | --- |
| 5 份 Task、4 份 WorkUnit 与原生 WorkItem 混排 | 预览报告 `unsupported_work_item_layout`，不能把历史兼容夹具当成当前可直接切换的工作区 |
| 目标被另一 UUID 占用 | 预览标记 `target_path_occupied` |
| 周期任务 | 保留开始与结束日期、每周频率、间隔和两种夏令时处理规则 |
| 前置工作缺失 | 拒绝加载 |

[初始清单](manifest.json)、[投影](projection.json)与[基线记录](evidence/baseline.log)按旧版本保留。最初的工作流、提案、显式迁移、跨版本回放和比较方式见[固定提交](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/tests/fixtures/workitem-phase1)。当前跨进程验收见[工程手册](../../../docs/engineering.md)。
