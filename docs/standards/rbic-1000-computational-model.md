# RBIC-1000 · 最小计算模型（Computational Model）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文定义计算组织的最小带标记状态转移系统：一个系统状态、九个核心转移与六项模型不变量。全部语义为非形式化；可执行参考模型（Rust）与形式化编码（TLA+）是 Phase 1 交付物，符合性要求见 MAS-9000（Planned）。本文不变量为候选性质，不是已证明的定理；证明义务属于 RBIC-9000（Draft）。

## 1. 职责与范围

**职责**：定义所有 RBIC 规范共同依赖的计算组织语义基础——计算组织状态由什么构成、哪些动作可以合法地改变它、每个动作在什么条件下被拒绝。后续标准（RBIC-2000 至 RBIC-5000）在本框架内展开各组件；其内容不得与本文的转移前置条件、后置条件和不变量冲突。

**最小性判据**：只保留陈述六项模型不变量（第 5 节）所必需的对象与转移。凡不是陈述不变量所必需的内容，一律推迟到对应展开规范：

| 内容 | 展开规范 |
| --- | --- |
| Intent 良构规则、Utility 语义、Continuous Intent 生命周期 | RBIC-1100（Draft） |
| Operation 契约字段细节与 Provider 发现 | RBIC-1200（Draft） |
| Scope 组合关系、Resource Domain 控制结构 | RBIC-2000（Draft）、RBIC-2100（Draft） |
| 权能不扩张关系 ⪯ 与资源代数 | RBIC-2200（Draft）、RBIC-9000（Draft） |
| Plan 合法性阶段、分阶段接纳 | RBIC-3000（Draft） |
| 元计算递归限制与 Trusted Base | RBIC-3100（Draft） |
| Channel 流控与背压 | RBIC-4100（Draft） |
| 分布式资源权威与部分失败接纳 | RBIC-4200（Draft） |
| Trace 完整性与 Evidence 校验细节 | RBIC-5000（Draft） |

**非目标**：不定义编程语言语义；不规定调度算法；不定义平台机制（归 MAS 与 CodeFlowOS Specifications）；不证明不变量。

## 2. 记号约定

1. Σ 仅在顶层表示系统状态；结构化对象元组内的符号为该对象局部。Plan 非形式化元组的约束分量记为 K（见 [RBIC-0001](rbic-0001-terminology.md) §2），避免与系统状态冲突。
2. 每个组件是以稳定身份（UUID，遵循仓库业务对象身份纪律）为键的记录集合；记录间引用只通过身份，不通过指针或位置。
3. `a` 遍历转移名；`Σ →a Σ′` 表示一步合法转移；`→*` 表示合法步的自反传递闭包。
4. `⪯` 表示权能不扩张关系，精确定义属于 RBIC-2200/9000；本文仅在前置条件中把它当作未解释谓词使用。
5. 本文全部定义为非形式化语义。与未来 TLA+ 编码或 Rust 参考模型冲突时，以通过符合性测试的编码为准，并修订本文。

## 3. 系统状态

Σ = (I, S, M, O, P, E, L, T)，分别对应意图、计算域、委托、操作、计划、执行状态、资源账本和计算轨迹：

| 组件 | 内容 | 关键身份 | 展开规范 |
| --- | --- | --- | --- |
| I | Intent 记录 | IntentId | RBIC-1100 |
| S | Scope 结构与 Resource Domain 注册表（含静态容量） | ScopeId、DomainId | RBIC-2000/2100 |
| M | Mandate 记录与生命周期状态 | MandateId | RBIC-2200 |
| O | Operation 契约与 Provider 绑定 | OperationId + version | RBIC-1200 |
| P | Plan 记录（Candidate / Admitted） | PlanId | RBIC-3000 |
| E | Invocation 与 Attempt 执行记录 | InvocationId、AttemptId | RBIC-4000 |
| L | 资源账本：append-only 的授予／消耗／回收条目 | EntryId | RBIC-2100/5000 |
| T | 计算轨迹：绑定执行身份的 append-only 观测事件 | EventId | RBIC-5000 |

### 3.1 I — Intent 记录

最小字段：目标 G、输入引用 X、约束 C、效用 U、验收规则 V（结构见 RBIC-0001 §2）。最小模型不定义独立的意图状态机：意图是否满足由 Evidence 对照 V 判定（RBIC-5000）；Intent 记录本身只登记提交者与来源委托。Continuous Intent 在最小模型中表示为同一 Intent 记录下的一系列 Invocation，其生命周期由 RBIC-1100 展开。

### 3.2 S — 计算域与资源域

Scope 记录包含：稳定身份、资源及资源域引用 R、拓扑 T_s、组织关系 H、默认策略 P_s、管理权威 A_s（结构见 RBIC-0001）。Resource Domain 注册表保存各域的静态容量；动态负载由 L 派生（未回收授予之和），不重复存储。Containment／Composition／Connectivity 三种关系及其结构约束由 RBIC-2000 展开。

### 3.3 M — 委托记录

字段见 RBIC-0001 的 `M = (issuer, subject, I, S, A, B, C, L)`。生命周期状态：Issued、Active、Exhausted、Expired、Revoked、Closed（RBIC-0001 冻结）。最小模型假设委托具有单一权威视图；分布式签发与校验由 RBIC-4200 展开。Exhausted／Expired 在最小模型中是转移时检查的条件而非后台定时器；期限的执行机制归 MAS-2000（Draft）。

### 3.4 O — Operation 契约

Operation 契约字段见 RBIC-0001 §2（Semantic、Effect、Determinism、Retry、Reuse、Cancellation、Interaction、Resource）。最小模型把 Provider 视为满足契约的抽象实现者，不建模 Provider 发现、健康检查与路由；绑定关系记录于 O。

### 3.5 P — Plan 记录

Plan 包含：目标 Intent、来源委托、Invocation 依赖结构 G_O、绑定 β、执行位置 λ、资源需求 Q、约束分量 K（见 RBIC-0001 §2）。状态：Candidate 与 Admitted（RBIC-0001 冻结）。被拒绝的计划不产生已接纳记录；显式 Discarded 状态与分阶段接纳由 RBIC-3000 展开。

### 3.6 E — 执行记录

E 持有 Invocation 及其有序 Attempt。Invocation 的执行记录在计划被接纳（admit）时物化；每个 Attempt 绑定唯一的 Execution Permit 与 epoch 栅栏值。Attempt 记录一经创建即不可变：不得覆盖或删除旧 Attempt 的身份和执行记录（RBIC-0001）。

### 3.7 L — 资源账本

L 是资源授予与消耗的权威记录，append-only。条目种类：grant（授予）、consume（消耗结算）、release（释放未用额度）、reclaim（确认回收）。每条绑定 Resource Domain、相关 Mandate 或 Attempt 身份、资源类型与数量。I1（Resource Conservation）对照 L 与 S 的静态容量检查。

### 3.8 T — 计算轨迹

T 是 append-only 观测日志；事件绑定 Attempt／Invocation 身份，记录事件种类与必要的载荷摘要。T 的完整性要求及其对 Recovery Safety 证明的影响属于 RBIC-5000。

## 4. 转移

以下九个转移构成最小模型的核心动作集。该列表只能通过修订本文扩展（术语纪律见 RBIC-0001 §4）。每个转移给出前置条件、后置条件与失败语义；**拒绝不产生状态变化，并在 T 中留下拒绝事件**。

### Invocation 状态转移边

| 当前状态 | 触发 | 下一状态 | 说明 |
| --- | --- | --- | --- |
| —（计划被接纳） | admit(p) | Admitted | 原子资源接纳；执行记录在此物化 |
| Admitted | 依赖推进（派生规则） | Ready | 全部前置 Invocation 已 Succeeded |
| Ready | observe(prepared) | Prepared | 执行器报告环境就绪 |
| Prepared | release | Released | 签发 Execution Permit，创建 Attempt |
| Released | observe(started) | Running | 执行器在许可下确认开始 |
| Running | commit | Succeeded | 验收通过，生成 Evidence |
| Running / Released | observe(终态结果事件) | Failed / Cancelled / OutcomeUnknown | 按 Operation 契约识别；OutcomeUnknown 阻断 reclaim |
| 终态且 Retry 契约允许 | 依赖推进 + release | Ready → … | 产生新 Attempt 与新 Permit，旧记录不可变 |

依赖推进是派生规则而非独立转移：前置 Invocation 全部 Succeeded 时，后继自动进入 Ready。冻结词表中的 Pending（尚未满足执行条件）在本最小单权威模型中主要出现于分阶段接纳（RBIC-3000）与 Continuous Intent（RBIC-1100）等扩展形态；本模型的执行记录自 Admitted 起物化。

### 4.1 submit — 提交计算意图

- **前置条件**：
  1. 提交者身份已知（Identity Authority，见 MAS-6000（Draft））；
  2. Intent i 良构——最小模型只要求 G 与 V 非空，完整良构规则由 RBIC-1100 展开；
  3. 提交者持有对目标计算域具有意图提交权的 Active Mandate，或为根签发者。
- **后置条件**：i 进入 I，登记提交者与来源委托。
- **失败语义**：任一前置不满足 → 拒绝，无状态变化，T 记录拒绝事件。

### 4.2 delegate — 派生计算委托

- **前置条件**：
  1. 父委托 m_p 为 Active；
  2. 委派者对拟授予的子权能范围具有委派权（Delegation Authority）；
  3. 子委托针对的 Intent 已存在于 I；
  4. 子 Scope ⊆ 父 Scope（按 RBIC-2000 的组合关系判定）；
  5. 对可加总的消耗型资源，预算满足非超额不等式 `C_spent + B_self_remaining + Σ_i B_child_i_remaining ≤ B_parent`；
  6. 权能不扩张：`A_child ⪯ A_parent`。
- **后置条件**：子委托 m 进入 M，状态 Issued→Active（签发时条件成立），记录派生链接；子委托消耗计入父级账目且不重复结算。
- **失败语义**：任一前置不满足 → 拒绝并留痕。RBIC-0001 的两条递归约束在此成为模型级前置条件；资源代数精确定义见 RBIC-2200（Draft）、RBIC-9000（Draft）。

### 4.3 propose — 生成候选计算方案

- **前置条件**：
  1. Planner 持有对目标 Scope 具有规划权的 Active Mandate——Planner 本身是 Operation（RBIC-0001），其自身 Invocation 在该委托下计量；
  2. 目标 Intent 存在于 I；
  3. p 只引用 O 中已注册的 Operation；
  4. Q 中的资源需求可表达为 m 所引 Scope 内的需求。
- **后置条件**：p 进入 P，状态 Candidate，绑定 (i, m)。
- **失败语义**：引用非法 → 拒绝并留痕。propose 不检查资源可用性——那是 admit 的职责；候选方案可以不可行。**合法的计划不一定立即可执行**（RBIC-0001）。
- **元计算注记**：由于 propose 必须发生在具有预算的 Active Mandate 之下，规划成本已被委托链约束——这是 I5 的模型级挂钩。递归深度限制与 Trusted Base 由 RBIC-3100 强制。

### 4.4 admit — 接纳资源请求

- **前置条件**：
  1. p 为 Candidate；
  2. 校验通过：绑定 β 有效、权能需求 ⊆ m.A、局部性约束在 m 的 Scope 内可满足；
  3. 对 Q 中每个资源域 d，其 Resource Authority 接受请求：`capacity(d) − outstanding_grants(d) ≥ requested(d)`。
- **后置条件**：p 状态 Admitted；L 追加与 (p, d, amount) 绑定的 Grant 条目；p 的各 Invocation 执行记录物化于 E，状态 Admitted。**接纳是原子的**：任一资源域不接受则全部不授予，不产生部分接纳。
- **失败语义**：任一需求不可接受 → 原子拒绝并留痕。单一权威视图为最小模型假设；分布式接纳与部分失败补偿见 RBIC-4200（Draft），逐 Invocation 的分阶段接纳见 RBIC-3000（Draft）——两者均列入第 7 节开放问题。

### 4.5 release — 释放执行许可

- **前置条件**：
  1. Invocation 属于 Admitted 计划且状态为 Prepared；
  2. 首次释放时 Attempt 记录尚不存在；重试时前一 Attempt 已终态且 Operation 的 Retry 契约允许；
  3. m 为 Active，剩余预算覆盖本次消耗（或既有 Grant 已覆盖）；
  4. L 中存在覆盖该 Attempt 需求的 Resource Grant；
  5. 执行者权能 ⊆ m.A。
- **后置条件**：创建新 Attempt 记录，绑定唯一 Execution Permit 与 epoch 栅栏值；Invocation 状态 Released。
- **失败语义**：Grant 缺失、委托过期或权能不足 → 拒绝并留痕。**未获有效许可的活动不能被合法释放**（I3）。

### 4.6 observe — 接收执行观测

- **前置条件**：观测者对该 Attempt 具有观测权（Execution Authority）；事件良构且绑定已存在的 Attempt 身份。
- **后置条件**：事件追加至 T。按事件种类产生状态效果：
  - `prepared` → Invocation Ready→Prepared；
  - `started` → Released→Running（执行器在许可下确认开始）；
  - 契约识别的终态结果事件 → Failed / Cancelled / OutcomeUnknown；
  - 其余进度事件仅入轨迹，不改变状态。
- **失败语义**：无权或畸形 → 拒绝并留痕。**observe 不得伪造成功**：Succeeded 只能来自 commit（I3、I6 的锚点）。

### 4.7 commit — 提交经过验证的结果

- **前置条件**：
  1. Invocation 处于 Running 且持有有效 Permit；
  2. 结果绑定 (AttemptId, PermitId, epoch)——栅栏校验拒绝过期或重复许可（stale fence）；
  3. 验收校验通过：对照 Intent 的 V 与 Operation 的 Semantic 契约。
- **后置条件**：Invocation → Succeeded；生成 Evidence，绑定验收契约、输入引用、执行身份与版本（RBIC-0001 §2）；登记 Artifact 引用（存储机制归 RBIC-5000／MAS-7000）；依赖推进规则使满足条件的后继进入 Ready。
- **失败语义**：校验失败 → 拒绝提交并留痕；Invocation 保持非终态，直至契约识别的确定结果观测到达。**幂等性**：同一 (Attempt, Permit) 的重复 commit 返回原 Evidence，不产生重复提交；同一 Attempt 下的冲突结果被拒绝并留痕（I6：重复消息不得导致非法重复提交）。

### 4.8 revoke — 撤销权能

- **前置条件**：撤销者对 m 具有撤销权（签发者或上级权威，Delegation Authority）。
- **后置条件**：m 状态 Revoked；阻止其下新的 admit 与 release。
- **失败语义**：无权限 → 拒绝并留痕。**撤销不停止已运行的执行**（RBIC-0001）：取消请求、实际终止与资源回收分别由后续 observe 与 reclaim 跟踪。

### 4.9 reclaim — 确认并回收资源

- **前置条件**：
  1. Attempt 处于终态 Succeeded / Failed / Cancelled——**OutcomeUnknown 阻断回收**，直至结果被确定（I6）；
  2. L 中存在该 Attempt 的未回收 Grant。
- **后置条件**：Grant 条目标记关闭；消耗结算入账；未用额度释放回资源域容量；L 与 T 追加回收记录。
- **失败语义**：对 OutcomeUnknown 的回收请求被拒绝并给出诊断。**幂等性**：对已回收 Attempt 的重复 reclaim 为无操作并留痕（I6：重复消息安全）。

## 5. 模型不变量

以下六项对应 RBIC-9000（Draft）的候选性质。全部为**候选、未证明**；本文只陈述其模型级形式，证明义务与反例搜索属于 RBIC-9000。

| 编号 | 不变量 | 对应候选性质 |
| --- | --- | --- |
| I1 | Resource Conservation：对任意资源域 d，未回收授予之和不超过 capacity(d)；任何 Grant 追加不得导致超额承诺；消耗针对授予结算且不重复计数 | 不可超额承诺的资源不会被重复授予 |
| I2 | Delegation Preservation：派生链上每步满足 `A_child ⪯ A_parent` 与预算非超额不等式；子委托消耗计入父级账目 | 子委托不会扩大父委托的资源预算及权能 |
| I3 | Execution Safety：无绑定 (Attempt, epoch) 有效 Execution Permit 的 Invocation 不得进入 Running；release 要求 Admitted 计划、Active 委托与既有 Grant 同时成立 | 未获得有效执行许可的活动不能被合法释放 |
| I4 | Semantic Refinement：以满足同一 Semantic+Effect 契约的另一 Provider／绑定替换 Attempt 的实现，在 Intent 约束范围内保持可观察语义；若完成时间、故障模式或外部可见交互属于 C 的范围，不得简单宣称等价（适用条件见 [RBIC-0000](rbic-0000-foundations.md) §6） | 执行方式改变后仍满足规定的可观察语义 |
| I5 | Metacomputation Boundedness：每次 propose 都发生在由既有委托链派生的 Active Mandate 之下，元计算成本受该链预算约束；递归深度限制由 RBIC-3100 的 Trusted Base 强制 | 元计算不会突破其自身预算和递归限制 |
| I6 | Recovery Safety：崩溃／重启后由 (T, L) 重建的状态满足 I1–I3；重复的 observe／commit／reclaim 消息幂等或被拒绝；OutcomeUnknown 阻断回收与自动重试 | 崩溃、失联与重复消息不会导致非法重复提交或资源授予 |

### 5.1 外部不变量映射

外部 Greenfield 规范的 INV-01–12 与本文及下游标准的归属映射（该材料无规范效力，映射用于覆盖性核对）：

| 外部不变量 | 归属 | 状态 |
| --- | --- | --- |
| INV-01 Scope 成员关系不产生执行、权限、资源分配 | RBIC-0001 §2 Scope、RBIC-2000 | 已覆盖 |
| INV-02 同一资源身份在同一权威分配域只计一次容量 | I1、RBIC-2200 §4.1 | 已覆盖 |
| INV-03 每个执行步骤具有可解析契约及不可变定义 Revision | RBIC-3000（Draft）／RBIC-4000（Draft） | 待展开 |
| INV-04 未授权或未知的严格约束不进入 dispatch | RBIC-2200 §4.4／§5.4、I3 | 已覆盖 |
| INV-05 Plan 生成不等于资源预留或外部效果发生 | RBIC-0001 Plan 段、propose／admit 分离 | 已覆盖 |
| INV-06 过期 Attempt 不得提交权威成功；外部效果需接收方独立防护 | commit 栅栏、RBIC-2200 §5.4 | 已覆盖（防护声明边界见 2200 §10 #9） |
| INV-07 无可靠核对时不得把不确定效果标成成功或未执行 | I6、RBIC-0001 OutcomeUnknown | 已覆盖 |
| INV-08 优化有明确等价／细化条件，未证明则保守 | I4 | 已覆盖 |
| INV-09 计划搜索与事件反馈受预算及取消控制 | I5、RBIC-2200 §4.2 | 已覆盖 |
| INV-10 用户定义与运行状态各有权威，不默默覆盖 | 存储与同步模型（storage-and-sync） | 已覆盖（现有文档） |
| INV-11 Provider 观察／能力声明不能授予权限 | RBIC-0001 Capability 段、RBIC-2200 §2 记录纪律 4 | 已覆盖 |
| INV-12 共享数据、订阅、缓存遵守访问与信息流限制 | RBIC-2000 §6、MAS-6000（Draft） | 部分覆盖，待 MAS-6000 |

## 6. 与现有实现的对应

本模型是对 mcbtodo 现有 Workflow／Agent 执行机制的语义一般化。下表为**对应参考，不是等价性声明**；当前行为以 [架构说明](../architecture.md)、[存储与同步模型](../storage-and-sync.md) 及其测试为准。

| 现有机制 | 模型元素 | 说明 |
| --- | --- | --- |
| Attempt Claim（不可重复取得外部执行权） | release：Permit 签发 + epoch 栅栏 | Claim 唯一性对应 Permit 唯一性与栅栏值 |
| Start 握手与 Prepare／Ready／Start 帧 | observe(prepared)、observe(started) | Daemon 持久化 Started 后记录计时起点 |
| 结果提交与验收校验 | commit：Succeeded + Evidence 绑定 | commit 对 (Attempt, Permit) 幂等 |
| `outcome_unknown` 保留与预算占用 | OutcomeUnknown 状态 + reclaim 阻断规则 | I6 的模型级形式 |
| Agent 预算预留（单一 SQLite 写事务） | L 的 Grant／Consume 条目 + admit 原子性 | 原子接纳对应单事务预留 |
| WorkflowRunStore 的 revision／epoch 追踪 | T 中绑定 Attempt 身份的 append-only 事件 | Trace 完整性影响 I6 证明 → RBIC-5000 |

重构时必须保留这些已建立的执行事务与恢复不变量；模型不授权任何绕过。

## 7. 开放问题

| # | 问题 | 归属规范 |
| --- | --- | --- |
| 1 | 跨多资源域计划的原子接纳 vs 分阶段／部分接纳及其补偿语义 | RBIC-3000/4200 |
| 2 | ⪯ 的精确定义与资源代数（路径别名、连接生命周期等反例的形式化） | RBIC-2200/9000 |
| 3 | Continuous Intent 的生命周期与意图级验收聚合 | RBIC-1100 |
| 4 | 分布式 admit：多 Resource Authority 的部分失败与协调 | RBIC-4200 |
| 5 | Channel 流控、背压及其预算计量 | RBIC-4100 |
| 6 | T 的完整性要求（全量轨迹 vs 采样）及其对 I6 证明的影响 | RBIC-5000 |
| 7 | Plan 的显式 Discarded 状态与候选阶段记录的清理 | RBIC-3000 |

## 8. 验收标准

本草案从 Draft 进入 Accepted 须满足：

1. TLA+ 编码覆盖 Σ 八个组件、九个转移的前后置条件与 I1–I6 的陈述（Phase 1 交付物）。
2. Rust 参考模型骨架通过每个转移失败路径的符合性用例；每项不变量至少完成一次反例搜索。
3. 术语一致性检查通过：对照 RBIC-0001，无未登记的新术语进入本文或引用本文的草案。
4. 第 7 节每个开放问题都有归属规范，且被至少一份下游标准草案引用。

## 9. 相关规范

- [RBIC-0000 · 计算思想宣言](rbic-0000-foundations.md)：动机、原则与非目标。
- [RBIC-0001 · 计算术语体系](rbic-0001-terminology.md)：本文使用的全部术语及其冻结语义。
- [标准索引](README.md)：编号、状态生命周期与完整登记。
