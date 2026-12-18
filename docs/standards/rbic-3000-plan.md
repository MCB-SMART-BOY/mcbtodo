# RBIC-3000 · Plan 标准（计算组合与方案合法性）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文展开 RBIC-0001 §2 的 Plan／Flow 与 RBIC-1000 的 propose／admit 语义：计算定义代数、编译与计划管线、Plan 记录与合法性、执行期重规划边界、规划器可信基线。全部语义非形式化；形式化编码属 Phase 1，证明义务属 RBIC-9000（Draft）。对齐记录见 §11。

## 1. 职责与范围

**职责**：定义从计算定义（Flow）到 Plan 的语义管线与 Plan 的合法性——表达式代数（Invoke／Seq／Let／If／Par／On）、编译层与接口、Plan 记录字段、Candidate→Admitted 的校验阶段、执行期重规划边界、规划器的可信基线循环。

**边界**：Operation 契约与 selector 归 RBIC-1200；授权与预算归 RBIC-2200；执行生命周期归 RBIC-4000（Draft）；优化规则归 RBIC-3200（Draft）；元计算递归上限归 RBIC-3100（Draft）；跨设备绑定归 RBIC-4200（Draft）；事件触发语义归 RBIC-5000（Draft）。

**非目标**：不冻结 DSL 语法；不选型 IR 技术（SSA／MLIR 等）；不定义调度策略；不证明优化规则。

## 2. 计算定义代数

首版参考表示（非最终 DSL 语法）：

```
Expr = Const(Value) | Invoke(OperationRef, Args, Selector)
     | Seq(Expr, Expr) | Let(binding, Expr, Expr)
     | If(PureBool, Expr, Expr) | Par(children, join_policy)
     | On(EventPattern, Expr, activation_policy)
```

语义规则：

1. `Seq`：左侧成功后才开始右侧；前值通过显式 binding 传递；失败或取消默认停止。
2. `Let`：绑定类型化结果；变量词法作用域不同于领域 Scope，不得混用。
3. `If`：只求值选中分支；谓词必须纯；所需外部读取先显式取得。
4. `Par`：首版有界并发、wait-all；不承诺完成顺序；失败后请求取消未完成分支，已发生效果不回滚；保留各分支结果与 Unknown；聚合输出按定义顺序而非完成顺序。
5. `On`：长期定义；每个被接纳事件产生独立 Execution，具有持久化激活 ID；激活策略定义边缘、重入、队列容量与溢出行为；首版仅支持显式 `on` 与 rising_edge，不默许持续高频激活。
6. 首版同步计算依赖 DAG；禁止无界递归与动态自修改；反馈仅通过受限事件机制。
7. Scope 的集合规则不得应用于 `Seq`／`Invoke`；重复调用同一 Operation 是两个逻辑效果身份，除非满足明确消除条件。

## 3. 编译与计划管线

| 层 | 输入／输出 | 不变量 |
| --- | --- | --- |
| Frontend | 结构化配置、Builder、未来 DSL → source AST | 诊断保留 span；解析不执行 |
| Semantic IR | 名称解析、类型、Scope、契约、激活语义 | 所有引用类型化；没有具体资源强制绑定 |
| Logical IR | 规范化计算及依赖、效果、候选实现约束 | 变换保留语义；保留来源映射 |
| Physical Plan | WorkUnit、Provider／Host 绑定、资源请求、Channel、前置条件 | 每步有契约、Mandate 要求与版本；计划不是预留 |
| Runtime State | Execution、Attempt、租约、游标、receipt | 不是 IR；单权威提交 |

接口草案：`parse(source) → Ast`；`check(ast, definition_snapshot) → SemanticIr`；`lower(semantic) → LogicalIr`；`optimize(logical, assumptions, budget) → (LogicalIr, RewriteReport)`；`bind(logical, environment, mandate) → Plan | NoFeasiblePlan`；`validate(plan, live_authority) → ValidatedPlan`。**ValidatedPlan 只表示当时通过检查，不得跳过 dispatch 前的动态校验**（RBIC-2200 §5.4）。

实现约束：首版 Rust enum／arena + 显式依赖索引（可选 petgraph），不预设 SSA／MLIR；需要多 dialect 或外部优化器时另行验证成本。DSL 未冻结，结构化配置与 Builder 先作为参考前端。

## 4. Plan 记录与合法性

Plan 字段：plan_id、definition_revision、contract_versions、environment snapshot、assumptions、mandate_id、invocation 结构与依赖、bindings（Operation→Provider／位置）、preconditions、resource requests、fallback、compiler version。

合法性阶段：

1. **静态合法性**：类型、效果、权能需求、局部性约束满足（Semantic／Logical IR）。
2. **绑定**：Provider／Host／位置绑定可行；候选资源需求可表达。
3. **校验**：对照 live authority 检查（本地与远端）；
4. **接纳**：RBIC-1000 §4.4 的原子资源接纳。

Candidate Plan 与 Admitted Plan 的区分保持 RBIC-0001：**合法的计划不一定立即可执行**；plan 生成不等于资源预留或外部效果发生（INV-05）。

**执行期重规划**：已启动步骤不可改写；未启动步骤仅在类型／效果、授权、资源、依赖与已提交结果兼容时重新规划，生成新 Plan Revision 与证据。未知效果阻止依赖它的自动重规划。

**快速路径**：已校验且未失效的本地 plan 直接进入 Kernel，无远程协调、无 LLM；简单操作仍保留必要的持久化与授权开销。

**失效**：定义变化 → 相关 IR 失效；资源离线 → 绑定失效；执行失败 → 恢复／核对；不全量重编译。

## 5. 规划器边界与可信基线

规划器生成或调整 Plan，但不得自行决定：是否取得远程资源；是否拥有读取权限；是否允许外部副作用；计算是否成功；是否绕过验收（RBIC-0001）。规划器是 Operation（RBIC-0001 §2），受 Mandate 预算约束（I5）。

可信基线循环：

1. 校验 Semantic／Logical IR 与 Mandate。
2. 对 exact／default_local 等可行候选执行稳定排序（FIFO／确定性绑定），用有限资源检查得 baseline 或明确 NoFeasiblePlan。
3. 仅当显式允许时分配 meta budget（wall time、CPU、内存、候选数、Token／费用、并发及深度）。
4. 搜索候选并独立检查可行性；按预计净收益选择，计入已花规划成本，不因沉没成本无限搜索。
5. 到截止时间、预算、无合理改进、取消或错误即停止；返回 best verified feasible 或 baseline。**区分“无已知可行计划”与“预算内未找到”**。

AI 仅是候选生成器，输出结构化建议；未经校验不进入执行。在线资源变化使 Plan assumptions 失效，执行前重新检查；历史预测不能当预留。递归深度与 Trusted Base 归 RBIC-3100（Draft）。

## 6. 失败语义

| 拒绝情形 | 触发点 |
| --- | --- |
| 类型错误、引用未注册 Operation | Semantic IR 校验 |
| 未知效果进入重写或依赖它的自动重规划 | 优化／重规划 |
| 绑定无可行 Provider／位置 | bind → NoFeasiblePlan（带原因） |
| 未满足 Mandate／权能需求 | validate／admit |
| 已启动步骤被改写 | 重规划边界 |
| 激活队列溢出未按契约处理 | 激活策略（block／reject／coalesce／drop_with_gap；事实事件默认不静默丢弃） |
| 预算耗尽且无 baseline | 明确无解或预算内未找到，不混同 |

## 7. 不变量

候选、未证明；证明义务属 RBIC-9000（Draft）。

| 编号 | 不变量 |
| --- | --- |
| P1 | Plan 不是预留：plan 生成不产生资源授予或外部效果（INV-05） |
| P2 | 已启动步骤不可改写；重规划只作用于兼容的未启动步骤 |
| P3 | 每步有契约、Mandate 要求与版本 |
| P4 | 相同输入快照下绑定确定（基线策略） |
| P5 | 激活身份持久：每个被接纳事件至多一个逻辑激活与 Execution |
| P6 | 优化保持可观察语义（细化 I4；规则见 RBIC-3200） |

## 8. 验收标准

1. save→close 与 close→save 结果不同；未选中分支不求值；有界并行失败语义；两个相同外部调用不被合并（T-03）。
2. 相同输入快照下确定性绑定；无可行计划报明确原因。
3. 重规划遵守已启动步骤不可变；过期 assumptions 在执行前复检。
4. 初始 Paused 不触发；每个事件至多一次逻辑激活；溢出按契约处理（T-05）。
5. TLA+ 编码覆盖 Expr 语义、管线层、Plan 记录与 P1–P6（Phase 1 交付物）。

## 9. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | DSL 语法、类型系统强度、长期流与反馈语义 | 研究项（RFC） |
| 2 | 分阶段／逐 Invocation 接纳与跨资源域补偿 | RBIC-3000 修订／RBIC-4200 |
| 3 | 观察等价中的活性、时间与资源可观察性 | RBIC-9000 |
| 4 | 运行中 Execution 的定义 Revision 绑定与切换边界 | RBIC-4000 |
| 5 | 完整表达式环境（Γ／eval）与语义分层的实现落点 | 本文 §3；类型分层 → MAS-3000 |

## 10. 相关规范

- [RBIC-0001](rbic-0001-terminology.md)、[RBIC-1000](rbic-1000-computational-model.md)、[RBIC-1200](rbic-1200-operation.md)、[RBIC-2200](rbic-2200-mandate.md)、[RBIC-2000](rbic-2000-scope.md)。
- [标准索引](README.md)。

## 11. 对齐记录

**来源**：2026-12-07，与外部 Greenfield 规范 `02-semantics/02-computation.md`、`03-compiler/01-ir.md`、`03-compiler/03-planning.md` 对齐（材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| Expr 代数（Const／Invoke／Seq／Let／If／Par／On）与求值规则 | 采纳 | §2 |
| 有界并发 wait-all、失败取消不回滚、聚合按定义顺序 | 采纳 | §2 |
| On 长期定义、持久激活 ID、激活策略、首版同步 DAG | 采纳 | §2 |
| 五层管线（Frontend→Semantic IR→Logical IR→Physical Plan→Runtime State） | 采纳 | §3 |
| 接口草案与 ValidatedPlan 语义 | 采纳 | §3 |
| Plan 记录字段与“计划不是预留” | 采纳 | §4 |
| 执行期重规划边界（未启动步骤、兼容条件、新 Revision） | 采纳 | §4 |
| 规划可信基线循环与“无解／未找到”区分 | 采纳 | §5 |
| 优化规则 R-01–08 与共享观察 | 不在本文展开 | RBIC-3200（Draft） |
| 元计算递归与 Trusted Base 层级 | 不在本文展开 | RBIC-3100（Draft） |
| IR 技术选型（enum/arena、petgraph、MLIR 等） | 实现候选 | MAS-3000（Draft） |
| 激活队列溢出与事件触发细节 | 事件语义 | RBIC-5000（Draft） |
