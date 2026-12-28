# Meros 集成边界

本页说明 Markdown 路径的图与投影。Linux 上的单根 SQLite 工作区见[常驻服务与日常命令](workspace-resident.md)和[空库示例](../examples/README.md)。

<a name="meros-integration"></a>

mcbtodo 把 **可重建的 WorkUnit 依赖图** 交给 Meros。用户编辑的 Markdown、历史事件和 Workflow 状态仍由 mcbtodo 管理。需要新增一个关系或查询时，先确定它是否有稳定身份、明确的更新来源和重复读取需求。

## 两条数据路径

| 问题 | 进程内实时图 | 只读交换快照 |
| --- | --- | --- |
| 输入 | [VaultObservation](../crates/vault/src/session.rs) 携带已校验的 Vault 和本次变更 | [投影契约](contracts/mcbtodo-projection-v1.md) 的 `manifest.json` 与 `records.ndjson` |
| 入口 | [MerosWorkUnitGraph::start_live](../crates/application/src/meros_graph.rs) | `ProjectionIndex::from_snapshot_bytes`、[ProjectionConsumer](../crates/meros-adapter/src/projection.rs) 或 `MerosWorkUnitGraph::snapshot` |
| 身份 | 当前库的业务 UUID 映射到本地 `ObjectId`。目录随 Store 一起重建 | 以库身份、对象种类和业务 UUID 定位，记录代次和删除信息 |
| 更新 | 已知基线可按 UUID 维护状态和直接边。缺失基线时从当前 Vault 重建 | 校验完整输入与引用，再发布新代次。投影格式无法表达库中记录时导出失败 |
| 用途 | 常驻 Daemon 的图查询和[共享视图](vault-views.md) | 独立验证、跨进程分析和快照回归 |

单次查询的 `query_work_unit_graph_once` 会捕获一次快照。调用方可以在缺少显式库身份等情况下回到领域图。实时路径无需先执行一次导出。日常工作台所读的待处理、可执行和时间轴数据还使用[应用层索引](../crates/application/src/meros_graph/daily.rs)，不能从 Meros 图单独还原。

## 一个关系如何进入图

以 B 依赖 A 为例。B 的 `depends_on` 含 A。适配器从 B 向 A 存储声明的引用，面向执行的依赖图按 A → B 展示。父子关系或时间相邻都不会产生这条依赖。

1. [TaskGraph](../crates/domain/src/graph.rs)用 `meros-dag` 保存直接前置、后继、顺序与位置。它自己维护状态和未满足前置数。只有完成才满足依赖。所有就绪节点按业务 UUID 取最小项，批量完成事件对选中的子图独立排序。
2. 日常加减前置和已审核的日计划提供确切边。完整声明、撤回时恢复的历史文档和外部编辑只在发生变化的行上求差。先撤销再加入，校验最终图。重排和未解决节点诊断与完整重建对照。计划绑定生成它的图，发布失败时直接丢弃。
3. [VaultSession](../crates/vault/src/session.rs)只在写前状态与整批已发布字节一致时安装该计划。其他编辑混入、文件改名或覆盖时重新核对实际输入。混合批次先按旧状态改边，再沿最终后继更新状态，阻塞位翻转与关系增删分别在两次观察间抵消。
4. [LiveGraph](../crates/meros-adapter/src/live.rs)在观察版本连续时将净变化交给 `BinaryRelation::insert_edge` 和 `remove_edge`。内存事务从较小的参与集合查找目标，拒绝不存在的删除、重复新增、并行边歧义与来源不符。若同时更新状态，失败会回滚整个事务。只改标题或截止日期可以跳过图事务。
5. 成员变化、共享旧快照等情况可能无法产生可靠的精确边集。此时使用完整声明和 `reconcile`，先分配新端点，再调整引用，最后删除不再使用的对象。交换快照也走声明路径。消费者基线缺失或版本不连续时，按当前 Vault 重建。提交成功后返回的业务变化对均按（依赖者，前置）解释。

[图更新代码](../crates/application/src/meros_graph/live.rs)用回执更新双向邻接。完成 A 后，B 如果还有未完成的前置 X，仍然阻塞，只更新剩余原因。判断可执行需要工作状态、依赖和业务规则，不能只看入边数。实时图不物化传递闭包。顺序未变时跳过排序比较，局部变化只在受影响区间计算行移动，大范围单项移动则旋转区间。`why` 的热点结果在目标的入边变化时失效，即使该工作仍处于阻塞状态。见[成本分解](vault-stages.md#工作依赖的变化传播)。

图和[活动日历](../crates/application/src/meros_graph/calendar.rs)分别保留最近一次可用的查询补丁。`ChangeWindow` 只管理进程内的版本连续性。持有当前版本时响应为空，同一旧版本的多个读者可重复读取同一补丁。游标落后、布局失效或服务重建时返回当前完整视图。业务写入版本、Store 修订和查询游标各有含义，不能互换。

## 根 Scope 切换时要改什么

以下是[Vault 标准](vault-standard.md)对投影的要求。当前快照的 [ExternalKey](../crates/meros-adapter/src/identity.rs)含库身份、对象种类和 UUID。直接把这个组合当成长期身份，会让迁出后的同一项工作在新根下看起来像新建。目标适配器按业务 UUID 识别对象，另记预期类型、位置、权威来源和观测进度。两个根同时声称可写且交接不明时，由 mcbtodo 暂停写入并核对。重建 Store 时允许更换全部本地 ID。

| 产品动作 | Meros 处理的计算 | mcbtodo 保留的决定 |
| --- | --- | --- |
| 把工作加入“本周复核” | 在显式 Scope 中维护直接成员，按需做集合查询 | 哪些主体可以收录、撤销哪一份声明、是否还有其他来源支持 |
| 把工作移到另一个项目 | 按 `home(child, scope)` 关系维护归属视图，提供图校验与差分 | 唯一管理归属、合法根、循环拒绝、权限重查和迁移范围。普通成员关系仍允许重叠和相互收录 |
| 增加前置或提交证据 | 投影带身份的具名关系，维护支持变化和 DAG | 哪些状态满足前置、证据绑定哪次修订、能否跨根保留。两份证据支持同一结论时，撤销一份不能删掉另一份 |

用两个消费者验证可复用性。让工作依赖与 evidence-index 分别跑过重复投递、同批增删、删除最后一份支持和游标缺口。只有两者对输入、失败和重建有同一要求时，再考虑把持久化游标校验、范围读取或快照发布抽到 Meros。Vault 的文件布局、移交、授权和副作用恢复继续由应用管理。实施步骤见[架构提案](vault-architecture.md)。

## 修改前先选归属

| 修改 | 归属与验证 |
| --- | --- |
| 新状态含义、完成条件、日历占用 | 在领域层和应用层统一规则。用[图一致性测试](../crates/meros-adapter/tests/graph_parity.rs)比较领域实现 |
| 新的存储关系或映射 | 在[适配器模型](../crates/meros-adapter/src/model.rs)声明，更新映射、删除与回滚测试。业务层只传业务身份 |
| 跨对象候选约束 | [候选校验器](../crates/meros-adapter/src/constraints.rs)区分 schema 接受与所有权、无环等业务约束。独立校验器不能替代真实发布前的 Vault 核对 |
| 新快照字段或种类 | 先改[交换契约](contracts/mcbtodo-projection-v1.md)，同步导出、拒绝路径与[固定向量](../crates/meros-adapter/tests/snapshot_vectors.rs) |
| 线程分区、排队、结果交付 | 参阅 [Runtime](meros-runtime.md)。业务排序、合并条件、过期版本处理由应用和 Daemon 决定 |

## Meros 0.5.0 的模型与业务身份

[适配器](../crates/meros-adapter/Cargo.toml)使用[锁文件](../Cargo.lock)指定的 `meros 0.5.0`，启用 `runtime`，Store 和编号来自同一份 `libmeros 0.2.0`。[领域层](../crates/domain/Cargo.toml)直接使用 `meros-dag 0.2.0`，关闭 `meros-graph` 后仍能独立校验 DAG。无需安装额外服务、转换 Markdown 或重写投影文件。

[适配器模型](../crates/meros-adapter/src/model.rs)把六类对象和五种引用声明在同一个 `adapter_model()` 中。实时图、单次快照和候选检查用 `.store()?` 创建普通 Store。投影消费者用 `.bound(store_id)?` 创建带代次标识的 Store。已有调用方仍可通过 `register_adapter` 向自己的 Store 注册同一组声明。

以 `WORK_UNITS` 为例，同一份 `Objects<T>` 负责注册 `WorkUnitPayload`、限定 `depends_on` 的两个角色和读取工作状态。登记引用和读回引用都遍历 `RefRel::ALL`。任务和工作单元都可以指向项目，`project` 的来源使用 `RoleTarget::Any`，目标仍限于项目。哪些来源可以引用项目由[投影契约](contracts/mcbtodo-projection-v1.md)校验。

### 何时能使用本地编号

[实时图](../crates/meros-adapter/src/live.rs)为每个 Store 建一个 `ObjectMap<Uuid>`。在同一次 `commit` 中，`keys.put` 分配或更新对象，随后解析前向引用并调整依赖。删除 A 时，事务内仍可用 `keys.key` 将已删除的边翻译成业务 UUID。提交成功后，图和映射一起生效。若 C 仍依赖 A，删除失败，连同批次中已写入的工作状态、新端点和其他边一起回滚。

[快照消费者](../crates/meros-adapter/src/projection.rs)还需要库身份、种类、摘要、代次和删除记录，由应用维护这些信息。写入时 `meros::put` 接收可选的现有编号。同类对象增量更新沿用编号，同一 UUID 换种类时先分配新对象，再改引用、删除旧对象。全量重建会换 Store，编号可能与旧对象重合。[代次测试](../crates/meros-adapter/tests/lifecycle.rs)验证构建失败时旧目录可用，成功后所有引用按新目录解释。

### 两份独立编辑怎样得到相同的依赖图

在 Linux ARM64 上，用 [0.7.3 的合并测试](../crates/meros-adapter/tests/constraints.rs)复制两份[同一 Markdown 库](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/projection-vault)，分别运行正式导出器。第一份新增一个项目，给实现任务的文件改名并将任务标记为完成。第二份新增一项依赖该实现的复核工作，此时复核仍受阻。

测试将复核文件复制到第一份库，再导出合并后的完整快照。由应用在源文件层决定采纳哪些修改。投影消费者每次读取同一库的一份完整快照，缺少的旧记录会被视为删除。它不会自动合并两个库，也不会为同一 UUID 的两个冲突版本选择胜者。

- 从两个旧快照分别增量更新，再与直接从磁盘导入合并结果的新消费者比较。三条路径都得到 10 个实体和 13 条引用。逐条记录摘要、按业务键查询的引用和工作图一致，复核任务已解除阻塞。两个旧消费者各自保留原有对象的编号，重复提交合并结果只回放。
- 在合并快照中再加入旧版实现任务，收到 `duplicate_external_id`。另在首次修改后注入失败，旧代次、目录与依赖图保持原样，移除注入后提交成功。
- 第二份库中复核任务的 `StoreId` 和 `ObjectId`，恰好与新消费者中实现任务的两个编号都相同。**跨消费者传递引用必须用外部键重新查询。** 当前投影 v1 的外部键由库身份、对象种类和业务 UUID 组成。不同库即使使用相同的任务 UUID，查找对方的完整外部键也不会命中。

恢复材料是 `manifest.json` 和 `records.ndjson`。新消费者从中重建当前对象与引用。旧消费者的删除记录和本地代次不会随快照迁移。单独重跑该场景用 `cargo test --locked -p mcbtodo-meros-adapter --test constraints independently_exported_edits`。

### 读取依赖时怎样发现不完整的关系

适配器自己注册的引用要求每个实例有一个来源和一个目标。用 `insert_in` 写入、`targets` 读回，按实例统计数量。两个实例即使指向同一项目也要计两次。应用确认每对端点唯一且由自己维护后，才用 `managed` 更新引用集合。

[GraphData::from_store](../crates/meros-adapter/src/graph.rs)也接受外部 Store。只按来源查，会漏掉只有目标的实例。只枚举匹配的端点对，又会漏掉缺少目标的依赖，可能把受阻的工作误判为就绪。完整读图时，`Links::strict_edges` 检查整个 `depends_on` 关系，拒绝缺失端点、多重绑定和额外角色。两个完整实例指向同一对端点时，适配器仍能报告重复依赖。即使没有工作单元，调用方也须注册该关系，未注册会报错。[图一致性测试](../crates/meros-adapter/tests/graph_parity.rs)区分这些情形与已注册的空图。

### mcbtodo 0.7.0 与 0.7.1 的样例核对记录

这两个版本各用独立临时 HOME，复制[投影样例](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/projection-vault)到默认 Markdown 库。启动 `mcbtodo serve` 前，将两个工作单元的 `status` 都改为 `todo`。下表中 A 是 `Read Specification`，B 是 `Implement Projection`。命令中的 A、B 代表完整标题或 UUID。

| 操作 | 两个版本的观察结果 |
| --- | --- |
| `next --ids`，再查 `why B --ids` | 两次都只返回 A |
| 先尝试 `done B` | 拒绝提前完成，B 仍等 A |
| `undepend B A`，再用 `depend B A` 恢复 | 移除后 A、B 都就绪，恢复后 B 再次等待 A |
| 尝试 `depend A B` 形成环 | 拒绝写入，`next` 仍只列 A |
| `done A --ids` | 只解锁 B，`why B --ids` 为空，A 已完成，B 仍是待办 |

两版返回的编号和拒绝诊断逐字节一致。停止服务后，让新旧程序分别打开对方更新过的样例库，`next --ids` 仍只列 B。这项检查覆盖上述 Markdown 样例。切换实际工作区与核对投影导出见[0.7.4 发行说明](release-0.7.4.md)。

将两版在同一时刻生成的投影交替导入[快照消费者](../crates/meros-adapter/src/projection.rs)，两种导入顺序下都得到 8 个实体、10 条关系和相同的依赖图。只改变导出器版本就会产生新的快照身份。消费者的发布代次从 1 变为 2，Store 修订号保持 12，再次提交同一份快照仅回放。见[版本切换回归测试](../crates/meros-adapter/tests/lifecycle.rs)。

## 如何验证

先用[依赖边界测试](../xtask/tests/dependency_boundary.rs)核对[注册表来源](dependency-maintenance.md)和工作区依赖，再验证实时图、投影和回退。应用层测试明确检查查询实际选用了 Meros 路径。

```sh
cargo test --locked -p mcbtodo-xtask --test dependency_boundary
cargo test --locked -p mcbtodo-meros-adapter
cargo test --locked -p mcbtodo-application --features meros-graph --test meros_graph --test concurrent_views
cargo test --locked -p mcbtodo-application --features meros-graph --lib meros_graph::
cargo test --locked -p mcbtodo --features meros-graph --test projection
cargo test --locked -p mcbtodo-vault --test projection_contract
```

若要测量更新成本，可另跑 `cargo xtask bench dependencies` 和 `cargo xtask bench live-graph`。

<a name="7-production-workunit-graph-integration-2026-12-17"></a>

## WorkUnit 图的接入记录

[2026-12-17 的生产图接入记录](archive/meros-integration.md#7-production-workunit-graph-integration-2026-12-17)记载了当时的查询路径和失败处理。[完整早期评估](archive/meros-integration.md)包含原型对照、接口缺口和演进建议。

<a name="stage-3-assessment"></a><a name="1-direct-dependency-feasibility"></a><a name="2-prototype-a-read-only-snapshot-projection-and-graph-queries"></a><a name="3-prototype-b-candidate-state-cross-object-constraints"></a>
<a name="4-adapter-ownership-and-staged-duplication-plan"></a><a name="5-api-gaps-observed"></a><a name="6-decision-and-remaining-verification"></a><a name="process-local-graph"></a>
<a name="exchange-and-failure-handling"></a><a name="earlier-m1-and-m2-checks-2026-12-17-linux-aarch64-rust-11001"></a>

[按原章节标题查阅历史全文](archive/meros-integration.md) · [工程历史目录](archive/README.md)
