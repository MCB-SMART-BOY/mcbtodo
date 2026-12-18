# RBIC-4000 · Execution 标准（执行、提交与恢复）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文展开 [RBIC-0001](rbic-0001-terminology.md) 的 Execution／Attempt 与 [RBIC-1000](rbic-1000-computational-model.md) 的 E 组件及 release／observe／commit／reclaim 语义：执行记录模型、外部执行状态到冻结词表的映射、提交协议、故障恢复、未知结果核对与补偿边界。本文只定义语义基线与设计约束，不宣称任何已验证实现或已证明定理；形式化编码属 Phase 1，证明义务属 RBIC-9000（Draft）。对齐记录见 §12。

## 1. 职责与范围

**职责**：定义一次 Execution 从创建、资源预留、派发、执行、提交到结算与恢复的语义——Execution／执行步骤／Attempt 的记录字段，状态如何合法推进，owner 与资源权威、远端接收方之间的提交协议，各类崩溃边界下可知什么、默认做什么，以及未知结果为何必须独立保留并先核对。

**边界**：

- Operation 契约、效果分类、重试语义与错误分类归 [RBIC-1200](rbic-1200-operation.md)；本文只使用其契约结论。
- Plan 生成、合法性与执行期重规划边界归 [RBIC-3000](rbic-3000-plan.md)；本文从已接纳 Plan 的执行记录开始。
- Mandate、Resource Grant、Execution Permit 的签发条件与预算约束归 [RBIC-2200](rbic-2200-mandate.md)；本文定义执行侧如何持有、校验与栅栏化这些许可。
- Scope 与 Resource Domain 的组织关系归 [RBIC-2000](rbic-2000-scope.md)；跨设备资源权威与 owner 权威转移归 RBIC-4200。
- Trace、Evidence、Artifact 与 Ledger 的完整性、校验与保留归 RBIC-5000；本文只要求提交与恢复所需的事件、回执和账目记录。
- Channel 流控、背压与持续交互归 RBIC-4100。

**本文非目标**：

1. 不定义调度算法、并发度或 Provider 选择策略。
2. 不定义分布式共识与 owner 自动 failover；默认恢复原 owner。
3. 不提供系统级通用回滚；补偿是新的显式 Operation。
4. 不宣称 exactly-once 投递或 exactly-once 外部效果。
5. 不规定平台机制（进程、容器、网络代理的具体实现）。
6. 不证明第 7 节不变量。

## 2. 记录模型

Execution、执行步骤与 Attempt 均以稳定身份为键，记录之间只通过身份引用。Attempt 一经创建即不可变；重试产生新的 Attempt 身份，不覆盖旧记录（RBIC-0001 §2）。

### 2.1 Execution 记录

| 字段 | 语义 | 约束 |
| --- | --- | --- |
| execution_id | Execution 的稳定身份 | 创建后不变；用户主动重新执行产生新 Execution |
| owner | 单一 Execution Authority | 同一 Execution 只有一个 owner；owner 故障默认恢复原 owner，不凭超时转移权威 |
| definition_revision | 计算定义 Revision | 绑定接纳时的定义快照；不得与包版本、协议版本、执行 ID 混用 |
| plan_revision | 已接纳 Plan 的 Revision | 绑定接纳时的方案；允许的重规划产生新 Revision 引用，不原地改写 |
| mandate_id | 单一 Mandate | 执行全程固定；子委托沿链衰减，不得用多个 Mandate 合并规避约束 |
| status | 聚合状态投影 | 取值见 §3；是步骤状态的投影，不是独立于步骤的权威 |
| created_at | 创建时间 | 仅用于诊断与展示；不单独决定事件身份、排序或冲突胜者 |

**语义基线**：Execution 是 owner 侧的提交与资源绑定聚合。一个 Execution 可以对应一个直接调用，也可以对应一个已接纳 Plan 的多个执行步骤；无论哪种形态，Attempt 都是具体执行尝试，不是 Execution 的替代身份。

### 2.2 执行步骤记录（Step／Work Unit）

外部材料以 WorkUnit 命名该记录。本文采纳其字段结构，但按 [RBIC-0001](rbic-0001-terminology.md) §6 的裁决，**不将 WorkUnit 采纳为新的核心术语，也不改变领域层 WorkUnit（可计时、可验收的最小管理单元）的语义**。本文的“执行步骤”是 Plan 的调度单位（Step／Invocation），与领域 WorkUnit 不得混用；外部 WorkUnit 仅作为该记录的来源名称保留在 §12 对齐记录中。

| 字段 | 语义 | 约束 |
| --- | --- | --- |
| step_id | 执行步骤在 Plan 内的稳定身份 | 已启动步骤不得改写；重规划只作用于兼容的未启动步骤 |
| dependency | 上游 step_id 集合及依赖边 | 首版为有界无环依赖；依赖推进是派生规则，不产生独立状态 |
| effect_identity | 逻辑效果身份（稳定 effect key） | 同一逻辑步骤的重试复用同一 effect_identity；不同参数不得共用 |

执行步骤记录可以附有状态投影与尝试引用，但状态推进必须服从 §3；`effect_identity` 的稳定性是接收方去重与核对能够工作的前提。

### 2.3 Attempt 记录

| 字段 | 语义 | 约束 |
| --- | --- | --- |
| attempt_id | 一次具体执行尝试的唯一身份 | 每次重试新建；旧记录不可覆盖或删除 |
| step_id | 所属执行步骤 | 同一 step 的多个 Attempt 共享 effect_identity，但各自独立栅栏 |
| fence | 单调栅栏值（epoch） | 绑定 Attempt 与 Execution Permit；旧 fence 的提交被拒绝 |
| host | 执行发生的 Host／Runtime Instance | 远端执行时记录实际执行位置 |
| lease | 资源权威签发的租约引用与有效期 | **不是 Execution Permit**；租约到期不终止旧执行者 |
| dispatch_state | 派发阶段标记（未派发／已写入 outbox／已发送／已确认，或契约定义的等价集合） | 描述传输阶段，不替代 receipt |
| receipt | 接收方持久化回执引用 | 至少绑定 effect_identity、fence、结果与证据引用；缺失时结果不能视为已知 |

### 2.4 记录纪律

1. **Attempt 不可变**：Attempt 的身份、fence、host、lease 与创建时执行记录不得被覆盖；失败后按 Retry 契约创建新 Attempt。
2. **单一 owner**：Execution 的状态提交只有一个权威；Worker 或远端不能自行把 owner 状态改成成功。
3. **三对象分离**：Mandate 表示组织与授权范围，Resource Grant／lease 表示已授予的资源额度，Execution Permit／fence 表示允许具体 Attempt 执行的许可；三者不得互相替代。
4. **receipt 不等于 Evidence**：receipt 只证明接收方持久化收到了某个请求及结果；是否 Succeeded 仍需按 Intent 的验收条件 V 与 Operation 的 Semantic 契约校验。
5. **两个权威不是单事务**：owner 与 Resource Authority 各自提交；资源关联持久化后创建 Attempt 与 dispatch intent；崩溃后核对孤儿预留，而不是假定预留与执行原子发生。
6. **Revision 分离**：definition_revision、plan_revision、契约 version、协议 version 与 execution_id 相互独立，不得混用。

## 3. 状态与推进

### 3.1 外部状态到冻结词表的映射

外部执行状态机含 Created、Validated、WaitingApproval、Ready、Reserved、Running、Succeeded、FailedKnown、Cancelling、Cancelled、OutcomeUnknown、Reconciling。本文将其映射到 RBIC-0001 的冻结词表；**不得因映射而新增基础状态**。

| 外部状态 | RBIC-0001 冻结词 | 说明 |
| --- | --- | --- |
| Created | Pending | 记录已创建，尚未满足执行条件 |
| Validated | Pending | 语义、权限与计划初验通过，但仍需审批或依赖推进 |
| WaitingApproval | Pending | 等待审批属于“尚未满足执行条件”，不是新状态 |
| Ready | Ready | 审批与依赖条件已满足 |
| Reserved | Admitted（环境就绪后 Prepared） | 资源请求已接纳；外部不区分环境准备阶段 |
| Running | Running | 外部将 RBIC 的 Released 与 Running 合并；`observe(started)` 后进入 |
| Succeeded | Succeeded | 所有契约要求均满足，且已有成功依据 |
| FailedKnown | Failed | 已知失败且无未决效果 |
| Cancelling | Running（另记取消请求事件） | 取消请求是独立事实，不是基础状态；停止确认前仍非终态 |
| Cancelled | Cancelled | 按契约确认取消；**不表示回滚** |
| OutcomeUnknown | OutcomeUnknown | 无法确定实际执行结果；必须保留 |
| Reconciling | OutcomeUnknown | **Reconciling 是 OutcomeUnknown 的核对处理，不是新基础状态**；只有可验证证据才能转终态 |

补充说明：

1. **Released 无外部独立状态**：外部状态机在 Reserved 之后直接进入 Running；RBIC 在持久化 dispatch intent、创建 Attempt 并签发 Execution Permit 时进入 Released，再由 `observe(started)` 进入 Running。映射不得把外部 Reserved 当作已经创建 Attempt。
2. **Cancelling 不映射为 Cancelled**：把取消请求直接映射为已取消会伪造“停止已确认”的事实，违反 RBIC-0001 与 RBIC-2200 §7。
3. **Reconciling 不是状态**：它是 owner 对 OutcomeUnknown 发起的核对活动，具有独立的证据记录；活动本身不改变基础状态。

### 3.2 合法推进边

| 当前状态 | 触发 | 后继状态 | 约束 |
| --- | --- | --- | --- |
| Pending | 审批与依赖满足 | Ready | 审批绑定字段变化即失效（RBIC-2200） |
| Pending／Ready／Admitted／Prepared | 取消，且确认未派发 | Cancelled | 释放已预留资源；不得假定已派发的执行可取消 |
| Ready | 资源接纳 | Admitted | 原子接纳；任一资源域不接受则整体不授予 |
| Admitted | 执行环境就绪 | Prepared | 环境准备不产生外部效果 |
| Prepared | 签发 Permit、创建 Attempt | Released | 必须已有覆盖该 Attempt 的 Grant 与 Active Mandate |
| Released | `observe(started)` | Running | 执行器在许可下确认开始 |
| Released／Running | 契约识别的确定失败且无未决效果 | Failed | 有未决效果时只能进入 OutcomeUnknown |
| Released／Running | 取消得到确认 | Cancelled | 未确认停止不得宣称 Cancelled |
| Running | 验收通过并 commit | Succeeded | 只来自 commit，`observe` 不得伪造成功 |
| Released／Running | 响应丢失或效果不可确定 | OutcomeUnknown | 阻断 reclaim 与自动重试 |
| Running | 取消请求 | Running（T 记录取消请求） | 请求本身不改变基础状态 |
| OutcomeUnknown | 发起核对 | OutcomeUnknown（Reconciling 活动） | 不产生新基础状态 |
| OutcomeUnknown | 可验证证据确定结果 | Succeeded／Failed／Cancelled | 证据必须记录来源与保证级别 |
| OutcomeUnknown | 核对仍无法确定 | OutcomeUnknown | 不得以超时或预算到期推定结果 |
| Failed／Cancelled（步骤级） | Retry 契约允许 | Ready | 产生新 Attempt 与新 fence；旧 Attempt 与旧 Execution 记录不可复活 |

规则：

1. 终态 Attempt 没有出边；步骤级重试只创建新 Attempt，不修改旧 Attempt。
2. 终态 Execution 不得被直接复活；用户主动重新执行产生新的 Execution。
3. 任何非法边被拒绝时不产生状态变化，并在 T 中留下拒绝事件。
4. 租约、TTL 或超时不是状态转移的充分条件；只有契约识别的观测、commit 或可验证核对证据才能决定终态。

### 3.3 聚合语义

1. Execution 的 `status` 是各执行步骤状态的投影，不能自行宣称成功或失败。
2. **Succeeded 仅表示所有契约要求满足**：所需步骤均有成功依据，验收条件 V 与 Semantic 契约均通过。
3. **部分效果不被掩盖**：并行分支的状态逐个持久化；聚合状态不得把已发生的部分效果报告为未发生。
4. **Unknown 优先**：存在未决效果时，聚合投影呈现 OutcomeUnknown，而不是用其他分支的成功或失败覆盖它。
5. **Cancelled 不表示回滚**：取消只表示按契约确认停止；已经发生的效果仍需单独记录与核对。
6. 聚合输出按定义顺序而非完成顺序呈现，但状态事实本身按实际发生顺序持久化。

## 4. 提交协议

### 4.1 五步提交

1. **创建待执行记录**：owner 在自己的事务中校验状态版本、激活 key／请求 key，创建待执行记录与请求去重记录。此时尚不允许发送任何请求。
2. **资源预留**：Resource Authority 原子预留资源并返回租约，owner 记录资源关联。owner 与资源权威不是一个事务；崩溃后必须核对孤儿预留，而不是假定预留已撤销。
3. **创建 Attempt 与 outbox intent**：资源关联持久化后，owner 以事务创建 Attempt 与 outbox dispatch intent。派发前再次检查状态版本、权限、租约与取消状态；远端接收方执行自己的 admission 校验。
4. **receipt 与条件提交**：receipt 与 owner 状态更新在同一事务内按 compare-and-set 完成；拒绝 stale fence；事件与状态更新同事务写入 outbox。
5. **释放与结算**：资源释放／结算可重放，按 reservation id 去重；停止无法确认的执行保持 quarantine，直至可验证安全，不得盲释放。

**崩溃边界声明**：若崩溃发生在外部效果与 receipt 之间，系统不能宣称原子性。owner 只保证其控制的状态机与提交记录；外部效果是否发生依赖接收方机制与核对证据。

### 4.2 三种保证

| 保证 | 内容 | 边界 |
| --- | --- | --- |
| 至少一次投递 | 消息可能重复、乱序或延迟；不得假定单次投递 | 重复是正常情况，不是异常 |
| owner 条件提交 | 状态更新以版本、Attempt、fence 为条件做 CAS | 旧 fence 的提交不得覆盖新权威状态 |
| 接收方去重 | 接收方原子地持久化 effect_identity 与效果，或提供可靠等价机制 | 仅在该 Operation 的 Retry／Reuse 契约声明时成立；必须明确保留期 |

三种保证的组合只能保证**权威状态不被非法重复提交**，不能推出系统级 exactly-once。外部接收方不验证 fence 时，拒绝旧 receipt 不能阻止其写文件或调用外部服务。

### 4.3 不宣称 exactly-once

本文明确拒绝为任意 Operation 宣称 exactly-once。即使接收方具备去重，也只在“去重键与效果原子持久化，且保留期覆盖所有可能重试”的条件下成立；超期后不得自动重试。该条件属于具体契约与接收方能力，不是 Execution 模型的普遍性质。

## 5. 故障与恢复

### 5.1 故障位置与默认行为

| 故障位置 | 可知事实 | 默认行为 |
| --- | --- | --- |
| 持久化 dispatch intent 前 | 未发出请求（实现须确保） | 安全恢复到 Ready，可取消或重试 |
| intent 后、发送前 | owner 无法确认是否已发送 | 按可重放协议处理或核对；不得假定未执行 |
| 远端接收但执行前 | 需远端 durable inbox 证明 | 可靠确认未执行才可重试；否则进入核对 |
| 外部效果后、receipt 前 | 效果可能已发生 | 进入 OutcomeUnknown，核对而非盲重试 |
| receipt 已 durable、响应丢失 | 远端可按 effect_identity 查询 | 拉取 receipt，幂等提交 |
| owner 提交后、释放前 | 执行状态已确定 | 按 reservation id 结算／释放；操作可重放 |
| 租约过期、旧执行者仍运行 | 可能仍有外部效果 | 接收者 fencing；无法保护时隔离或核对 |

### 5.2 Fencing、租约与权威恢复

1. **fence 单调**：每次 release 签发新的 Attempt 与不低于前值的 fence；commit 必须绑定有效 (Attempt, Permit, fence)。
2. **旧权威不得提交**：stale fence 的 receipt 或 commit 被拒绝并留痕；拒绝不得改变 owner 状态。
3. **租约到期不等于停止**：资源租约到期不终止旧执行者，也不证明外部效果停止；系统不得仅凭租约到期释放资源。
4. **接收方防护边界**：能校验收到的 fence 的接收方必须拒绝旧 fence 请求；不能校验 fence 的接收方，其外部效果不在 owner 的栅栏保护范围内，必须按 §6 核对或隔离，且不得声称受保护。
5. **owner 恢复**：跨设备 owner 崩溃默认恢复原 owner；不凭超时自动转移权威。自动 failover 见 §10。
6. **quarantine**：无法确认停止的独占资源或未知效果保持隔离，直至可验证安全；隔离期间不重复授予。

## 6. 未知结果与核对

### 6.1 OutcomeUnknown 与 Reconcile

OutcomeUnknown 是独立的一等状态：系统既不能认为执行失败，也不能假设可以安全重试。只有核对（Reconcile）能够改变它。

核对可以使用的证据来源：

1. 外部系统的事实查询或状态读取；
2. 接收方的持久化 receipt；
3. 接收方按 effect_identity 提供的幂等查询；
4. 人工提供的证据与操作记录。

核对记录必须包含：证据来源、置信／保证级别、操作人（如适用）、时间及被核对的对象身份。核对结果：

- 有可验证证据证明成功、失败或取消 → 转入对应终态；
- 仍无法确认 → 保持 OutcomeUnknown，不得以超时、预算到期或“看起来没发生”推定结果；
- 人工批准新的独立 Operation 时，必须展示重复效果的风险，并作为新的授权与新的 receipt 记录。

### 6.2 重试边界

1. 未派发且可证明未发出请求的执行可以安全恢复与重试。
2. 远端可靠确认未执行的执行可以重试。
3. 只有 Operation 的 Retry 契约明确允许，或接收方去重契约满足时，才可重试已派发步骤。
4. OutcomeUnknown 不得盲重试；必须先核对。
5. 终态 Execution 不直接复活；步骤级重试创建新 Attempt，用户重新执行创建新 Execution。

### 6.3 补偿是新 Operation

补偿不是系统级通用回滚，也不是把旧 Execution 改成 Succeeded 或 Cancelled 的手段。补偿是一个新的显式 Operation：具有独立契约、独立授权、独立资源预算、独立 Execution 与独立 receipt。原 Execution 的已发生效果保持如实记录；补偿是否成功由新 Operation 自己的验收条件判定。

## 7. 不变量

以下为候选、未证明性质；证明义务属 RBIC-9000（Draft）。E1–E6 细化 [RBIC-1000](rbic-1000-computational-model.md) §5 的 I3、I6；I1、I2 的资源与委托面仍以其归属规范为准，本文不重新证明。

| 编号 | 不变量 | 对应 RBIC-1000 |
| --- | --- | --- |
| E1 | 状态合法推进：Execution／步骤／Attempt 只沿 §3.2 的边推进；拒绝不改变状态并在 T 留痕；终态 Attempt 不可复活，终态 Execution 不直接复活 | I6（细化） |
| E2 | 栅栏单调：commit 与 receipt 必须绑定当前有效的 (Attempt, Permit, fence)；旧 fence 的提交被拒绝，不得覆盖新权威结果 | I3、I6（细化） |
| E3 | 部分效果不被掩盖：聚合状态不得把已发生的外部效果报告为未发生；存在未决效果时呈现 OutcomeUnknown | I6（新增细化） |
| E4 | 未知阻断：OutcomeUnknown 阻断 reclaim 与自动重试；只有可验证的核对证据能确定结果 | I6 |
| E5 | 条件提交唯一：owner 状态更新与 receipt 同事务 CAS；同一 (Attempt, effect_identity) 的重复 receipt 幂等或被拒绝 | I6 |
| E6 | 记录不可变：Attempt 的身份与执行记录创建后不可覆盖或删除；重试产生新 attempt_id、新 fence，复用 effect_identity | I3、RBIC-0001 |

## 8. 失败语义

与 RBIC-1000 §4 一致：拒绝不产生状态变化，并在 T 中留下拒绝事件。

| 拒绝情形 | 触发点 |
| --- | --- |
| 非法状态转换（如 Created／Pending 直接进入 Running，或终态再次推进） | 状态推进校验 |
| 状态版本、激活 key 或请求 key 冲突 | 创建待执行记录／条件提交 |
| 资源预留失败、租约无效或资源关联未持久化 | 资源预留／创建 Attempt |
| 派发前版本、权限、租约或取消复检失败 | dispatch |
| receipt 或 commit 的 fence 过期、重复或与 Attempt 不匹配 | 条件提交 |
| receipt 与 effect_identity 不匹配，或同一 effect key 参数不同 | 接收方去重／提交 |
| 对 OutcomeUnknown 的自动重试或 reclaim | 重试检查／reclaim |
| 停止无法确认却请求释放资源 | 释放／结算 |
| 外部接收方不验证 fence 却声称外部效果受保护 | 契约／验收 |
| 把补偿当作系统级回滚，或修改原 Execution 记录来“抵消”效果 | 补偿操作 |

## 9. 验收标准

本草案从 Draft 进入 Accepted 须满足：

1. **T-07 状态合法性**：§3.2 的非法转换逐条被拒绝且留痕；终态 Attempt 与终态 Execution 不被复活；Cancelling 不被映射为 Cancelled。
2. **T-08 崩溃边界**：在持久化 intent 前／后、远端接收未执行、外部效果后 receipt 前、receipt durable 后响应丢失、owner 提交后释放前、租约过期旧执行者仍运行六类边界分别注入故障；断言无非法状态推进、无过期权威成功提交、无盲重试。
3. **T-09 fencing**：stale fence 的 receipt／commit 被拒绝；模拟外部接收方**分别**验证支持 fence 与不支持 fence 的行为，不支持时不得声称外部效果受保护。
4. 重复、乱序、延迟、网络分区、时钟偏移、磁盘满与撤销并发下，至少一次投递不产生重复权威提交；接收方去重按契约生效。
5. OutcomeUnknown 的核对记录包含证据来源、置信／保证级别、操作人与时间；无法确认时保持 Unknown。
6. 补偿以新 Operation 执行，具有独立授权与 receipt，原 Execution 效果记录不被改写。
7. TLA+ 编码覆盖记录模式、状态映射、提交协议与 E1–E6（Phase 1 交付物）。
8. 术语一致性检查通过：对照 RBIC-0001，无未登记的新基础状态或核心术语进入本文。

## 10. 开放问题

| # | 问题 | 归属规范 |
| --- | --- | --- |
| 1 | 自动 owner failover：权威转移、共识、旧 owner 仍运行时的一致性 | RBIC-4200 |
| 2 | 审批等待（WaitingApproval）到 Pending／Ready 的映射细化：审批失效、重放与并行分支上的审批聚合 | 本文修订／RBIC-2200 |
| 3 | 外部接收方去重键的保留期、超期后的处理，以及“效果受保护”声明边界 | 本文修订／RBIC-4200 |
| 4 | Execution 聚合状态与步骤／Attempt 状态投影的精确规则（并行分支、部分成功、未知优先） | 本文修订／RBIC-9000 |

## 11. 相关规范

- [RBIC-0000 · 计算思想宣言](rbic-0000-foundations.md)：原则与非目标。
- [RBIC-0001 · 计算术语体系](rbic-0001-terminology.md)：Execution、Attempt 与基础状态词表。
- [RBIC-1000 · 最小计算模型](rbic-1000-computational-model.md)：E 组件、release／observe／commit／reclaim 与 I1–I6。
- [RBIC-1200 · Operation 标准](rbic-1200-operation.md)：契约、效果、重试与错误分类。
- [RBIC-2000 · Scope 标准](rbic-2000-scope.md)：计算域与资源组织边界。
- [RBIC-2200 · Mandate 标准](rbic-2200-mandate.md)：委托、Resource Grant、Execution Permit 与撤销。
- [RBIC-3000 · Plan 标准](rbic-3000-plan.md)：Plan 记录、合法性与重规划边界。
- [标准索引](README.md)：编号、状态生命周期与完整登记。

后续展开：RBIC-4100、RBIC-4200、RBIC-5000、RBIC-9000。

## 12. 对齐记录

**来源**：2026-12-07，与外部 Greenfield 规范 `05-runtime/01-kernel-execution.md`、`05-runtime/03-recovery.md` 及 `rfcs/0003-authority-and-failure.md` 对齐；术语裁决参照 [RBIC-0001](rbic-0001-terminology.md) §6，转移骨架参照 [RBIC-1000](rbic-1000-computational-model.md) §4。该外部材料无规范效力；下列内容写入本文后成为本仓库执行语义基线。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| Execution／WorkUnit／Attempt 记录字段 | 采纳字段结构；WorkUnit 不作为新核心术语，本文以“执行步骤（Step）”记录承载，领域 WorkUnit 语义不变 | §2 |
| 外部 12 状态执行状态机 | 采纳并映射到 RBIC-0001 冻结词表，不新增基础状态 | §3.1 |
| Reconciling | 裁决为 OutcomeUnknown 的核对处理，不是新基础状态 | §3.1、§6 |
| Cancelling | 裁决为“取消请求已发出”的独立事实（T 事件）；停止确认前不进入 Cancelled | §3.1、§3.2 |
| Reserved 与 Released 的粒度差异 | 外部将资源接纳到开始执行合并；本文保留 Admitted／Prepared／Released 的区分 | §3.1 |
| 聚合状态不掩盖部分效果、并行分支逐个持久化、Unknown 优先、Succeeded 全要求、Cancelled 不回滚 | 采纳 | §3.3 |
| 五步提交协议（待执行记录→预留→Attempt／outbox→receipt CAS→可重放释放） | 采纳 | §4.1 |
| 至少一次投递、owner 条件提交、接收方去重 | 采纳；明确三者组合不推出 exactly-once | §4.2、§4.3 |
| 故障位置→可知事实→默认行为表 | 采纳 | §5.1 |
| 租约过期旧执行者仍运行；接收者 fencing；不能保护则隔离／核对 | 采纳 | §5.2 |
| 跨设备 owner 崩溃默认恢复原 owner，不凭超时转移权威 | 采纳原则 | §5.2 |
| OutcomeUnknown 独立、核对而非盲重试；核对记录来源、置信／保证级别、操作人与时间 | 采纳 | §6.1 |
| 补偿是新的显式 Operation，具有独立契约与 receipt，不是系统级回滚 | 采纳 | §6.3 |
| 单 Execution owner、各 Host 独立 allocator、可选 Coordinator | 分布式组织细节，不在本文展开 | RBIC-4200 |
| 故障注入清单与 T-07／T-08／T-09 | 采纳为验收场景 | §9 |
| 对任意 Operation 宣称 exactly-once | 明确拒绝 | §4.3 |
| 审批等待的状态映射细化 | 部分采纳，细化延期 | §10 #2 |
| 外部接收方去重保留期与超期处理 | 延期 | §10 #3 |
| 自动 owner failover | 延期；需共识与一致性设计 | RBIC-4200 |

**延期项**：

1. 自动 owner failover、跨设备权威转移与 Coordinator 拓扑 → RBIC-4200。
2. 审批记录持久化、审批等待的状态映射与失效重放 → 本文修订／RBIC-2200。
3. 外部接收方去重保留期、超期后处理与保护声明边界 → 本文修订／RBIC-4200。
4. Execution 聚合状态的精确投影规则 → 本文修订／RBIC-9000。
