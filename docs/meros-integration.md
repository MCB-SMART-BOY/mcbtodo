# Meros 集成边界

<a name="meros-integration"></a>

mcbtodo 把 **可重建的 WorkUnit 依赖图** 交给 Meros。用户编辑的 Markdown、历史事件和 Workflow 状态仍由 mcbtodo 管理。需要新增一个关系或查询时，先确定它是否有稳定身份、明确的更新来源和重复读取需求。

## 两条数据路径

| 问题 | 进程内实时图 | 只读交换快照 |
| --- | --- | --- |
| 输入 | [VaultObservation](../crates/vault/src/session.rs) 携带已校验的 Vault 和本次变更 | [投影 v1](contracts/mcbtodo-projection-v1.md) 的 `manifest.json` 与 `records.ndjson` |
| 入口 | [MerosWorkUnitGraph::start_live](../crates/application/src/meros_graph.rs) | `ProjectionIndex::from_snapshot_bytes`、[ProjectionConsumer](../crates/meros-adapter/src/projection.rs) 或 `MerosWorkUnitGraph::snapshot` |
| 身份 | 当前库的业务 UUID 映射到本地 `ObjectId`。目录随 Store 一起重建 | 以库身份、对象种类和业务 UUID 定位，记录代次和删除信息 |
| 更新 | 已知基线可按 UUID 维护状态和直接边。缺失基线时从当前 Vault 重建 | 校验完整输入与引用，再发布新代次。投影格式无法表达库中记录时导出失败 |
| 用途 | 常驻 Daemon 的图查询和[共享视图](vault-views.md) | 独立验证、跨进程分析和快照回归 |

单次查询的 `query_work_unit_graph_once` 会捕获一次快照。调用方可以在缺少显式库身份等情况下回到领域图。实时路径无需先执行一次导出。日常工作台所读的待处理、可执行和时间轴数据还使用[应用层索引](../crates/application/src/meros_graph/daily.rs)，不能从 Meros 图单独还原。

## 一个关系如何进入图

以 B 依赖 A 为例。B 的 `depends_on` 含 A。适配器从 B 向 A 存储声明的引用，面向执行的依赖图按 A → B 展示。父子关系或时间相邻都不会产生这条依赖。

1. [Vault](../crates/vault/src/lib.rs)解析文档，领域层确认 UUID、对象类型、引用和无环条件。多次编辑以最终候选图为准。
2. [LiveGraph::apply](../crates/meros-adapter/src/live.rs)在同一次 `meros::commit` 内先分配端点，再替换直接引用。删除时先解除被删源的出边，再删除对象。存活对象仍引用被删目标会导致失败。提交成功后才更新业务 UUID 与对象 ID 的双向目录。
3. 单纯完成 A 时，`apply_statuses` 可以跳过直接边。应用层重算受影响的后继。如果 B 还依赖未完成的 X，就保留阻塞，只更新剩余前置原因。[图更新代码](../crates/application/src/meros_graph/live.rs)按来源版本决定增量更新还是重建。

`apply` 返回的 `Commit<bool>` 中，布尔值表示成员或依赖变化。状态变化也可能推进 Store 修订。标题、截止日变化可以完全跳过图事务。这里没有物化传递闭包，也没有把所有原生 WorkItem 编辑或调度规则统一到 Meros Store。

## 修改前先选归属

| 修改 | 归属与验证 |
| --- | --- |
| 新状态含义、完成条件、日历占用 | 在领域层和应用层统一规则。用[图一致性测试](../crates/meros-adapter/tests/graph_parity.rs)比较领域实现 |
| 新的存储关系或映射 | 在[适配器模型](../crates/meros-adapter/src/model.rs)声明，更新映射、删除与回滚测试。业务层只传业务身份 |
| 跨对象候选约束 | [候选校验器](../crates/meros-adapter/src/constraints.rs)区分 schema 接受与所有权、无环等业务约束。独立校验器不能替代真实发布前的 Vault 核对 |
| 新快照字段或种类 | 先改[交换契约](contracts/mcbtodo-projection-v1.md)，同步导出、拒绝路径与[固定向量](../crates/meros-adapter/tests/snapshot_vectors.rs) |
| 线程分区、排队、结果交付 | 参阅 [Runtime](meros-runtime.md)。业务排序、合并条件、过期版本处理由应用和 Daemon 决定 |

## 如何验证

根工作区从 crates.io 引入启用 `runtime` 的 `meros 0.3`。只有 [mcbtodo-meros-adapter](../crates/meros-adapter/Cargo.toml)直接依赖该 facade。调整依赖时同时运行[依赖边界测试](../xtask/tests/dependency_boundary.rs)。

```sh
cargo test --locked -p mcbtodo-xtask --test dependency_boundary
cargo test --locked -p mcbtodo-meros-adapter
cargo test --locked -p mcbtodo-application --test meros_graph
cargo test --locked -p mcbtodo-vault --test projection_contract
```

<a name="7-production-workunit-graph-integration-2026-12-17"></a>

## WorkUnit 图的接入记录

[2026-12-17 的生产图接入记录](archive/meros-integration.md#7-production-workunit-graph-integration-2026-12-17)记载了当时的查询路径和失败处理。[完整早期评估](archive/meros-integration.md)包含原型对照、接口缺口和演进建议。

<a name="stage-3-assessment"></a><a name="1-direct-dependency-feasibility"></a><a name="2-prototype-a-read-only-snapshot-projection-and-graph-queries"></a><a name="3-prototype-b-candidate-state-cross-object-constraints"></a>
<a name="4-adapter-ownership-and-staged-duplication-plan"></a><a name="5-api-gaps-observed"></a><a name="6-decision-and-remaining-verification"></a><a name="process-local-graph"></a>
<a name="exchange-and-failure-handling"></a><a name="earlier-m1-and-m2-checks-2026-12-17-linux-aarch64-rust-11001"></a>

[按原章节标题查阅历史全文](archive/meros-integration.md) · [工程历史目录](archive/README.md)
