# RBIC-1200 · Operation 标准（计算操作契约）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文展开 RBIC-0001 §2 的 Operation／Provider／Capability／Binding 与 Invocation 语义：契约字段、效果模型、重试与幂等、调用选择规则、错误分类。全部语义非形式化；形式化编码属 Phase 1，证明义务属 RBIC-9000（Draft）。对齐记录见 §12。

## 1. 职责与范围

**职责**：定义 Operation 契约与 Invocation 调用的语义边界——契约字段、效果（EffectSet）模型、重试语义、selector 选择规则、错误分类与契约版本规则。本文是 RBIC-1000 中 O 组件与 propose／admit 校验的展开规范。

**边界**：授权与预算归 RBIC-2200；执行生命周期与提交协议归 RBIC-4000（Draft）；资源描述归 RBIC-2100（Draft）；优化与复用规则归 RBIC-3200（Draft）；Provider 生命周期与 SDK 工程归 MAS-3000（Draft）。

**非目标**：不定义实现语言或二进制接口；不定义调度；不证明优化规则。

## 2. Operation 契约

字段：

| 字段 | 内容 |
| --- | --- |
| contract_id + version | 契约身份与版本；版本独立于包版本、协议版本与定义 Revision |
| inputs／outputs／errors | 类型化输入、输出与错误 |
| preconditions | 调用前置条件（环境、数据、授权需求） |
| guarantees | 契约保证（结果、质量、可观察行为） |
| effects | 参数化 EffectSet（§3） |
| retry | RetrySemantics（§4） |
| resources | 资源需求与约束 |
| locality | 位置与拓扑约束 |
| authority | 所需的权能需求（仅是需求，不是授权） |
| execution | 交互契约（是否需持续交互、取消语义） |

规则：

1. 已发布契约版本不可变；不兼容变更发布新版本，旧版本保持可引用（运行中 Execution 固定其版本）。
2. Provider 注册时声明支持的契约版本、平台、效果实现边界、资源控制能力与可检查的幂等能力；不匹配拒绝接入。
3. Capability 是环境陈述，可能过期；执行前验证可用性，不构成授权（RBIC-0001 §2）。

## 3. 效果模型（EffectSet）

| 效果 | 标注内容 | 默认优化倾向 |
| --- | --- | --- |
| Pure | 只依赖明确输入；确定性与终止条件 | 满足契约可复用 |
| Read | 对象、版本、时效 | 版本一致才考虑复用 |
| Write | 对象、冲突域、顺序 | 不任意移动或删除 |
| Observe | 来源、采样、时间、投递、生命周期 | 兼容才共享 |
| Acquire／Release | 资源、数量、租约与生命周期 | 不独立移动 |
| External | 外部接收方、可见效果、receipt | 默认不重排或重试 |
| Nondeterministic | 随机／模型／时钟等依赖 | 不假设相同输出 |
| Unknown | 无可信效果信息 | 最保守屏障 |

规则：

1. 效果是参数化集合，不是互斥枚举（模型调用可同时是 External、Nondeterministic 并消耗 Token）。
2. `pure` 不等于必然终止或无计算成本；缓存还须考虑错误语义、执行成本可见性与授权。
3. 外部命令默认 Unknown；用户声明或 Provider 自报不能自动获得可信优化资格。内置 Provider 由代码评审与符合性测试支撑；外部插件默认不信任。
4. 非确定性 Provider 的替换只能通过明确结果契约与质量约束的 refinement（RBIC-1000 I4、RBIC-3200）。
5. 未知效果阻止依赖它的自动重排、消除与共享。

## 4. 重试与幂等

RetrySemantics 取值：NeverAfterDispatch／ReceiverDeduplicates／SafeRead／ReconcileBeforeRetry。

规则：

1. 逻辑步骤使用稳定 effect key；重试产生新 Attempt、新 AttemptId，不覆盖旧记录（RBIC-0001）。
2. 接收方去重的 key 作用域、保存期限与冲突处理属于契约；同 key 不同参数必须拒绝。
3. 幂等声明必须标注适用参数与对象版本；“幂等”不是无条件属性。
4. 缺少 receipt 或核对时不得假设重试安全（RBIC-1000 I6）。

## 5. Invocation 与 selector

Invocation = Operation 引用 + 确定输入 + selector。selector 取值：

| selector | 语义 |
| --- | --- |
| exact(id) | 固定 Provider／实现 |
| default_local | 使用配置的本地默认实现；未配置时报错 |
| best_feasible | 在可行候选内按显式策略选择（高级规划） |
| all | 显式 fanout，必须有界 |

规则：

1. 多候选且无 selector 的调用报歧义。
2. selector 的选择记录在 Plan 绑定中；运行时不得静默替换用户显式指定的程序（RBIC-0001 §2）。
3. 选择只决定“用什么实现”，不决定授权；授权仍由 Mandate／Grant／Permit 决定（RBIC-2200）。

## 6. 错误分类

| 错误类 | 含义 |
| --- | --- |
| InvalidInput | 输入不满足契约 |
| Denied | 授权拒绝 |
| Unavailable | 环境／Provider 不可用 |
| BudgetExceeded | 预算不足 |
| Cancelled | 按契约确认取消 |
| FailedKnown | 确定失败 |
| OutcomeUnknown | 无法确定结果 |

规则：超时不等于没有发生外部效果；取消是协作请求，有界等待后未确认效果进入 Unknown；不得保证已经发出的不可撤销效果消失。类型错误不进入 Plan。

## 7. 契约实例

| 契约 | 效果与性质 |
| --- | --- |
| `fs.hash(content_ref, algorithm) -> digest` | 纯计算、内容地址、算法与版本明确，可复用；读取内容本身须授权 |
| `browser.open(url) -> receipt` | 外部效果；重复调用不保证无影响；缺少 receipt 时为 Unknown；启动请求成功不等于页面已加载 |
| `media.playback.status` | Read／Observe，带来源 epoch 与版本；当前状态不等于事件 |

## 8. 不变量

候选、未证明；证明义务属 RBIC-9000（Draft）。

| 编号 | 不变量 |
| --- | --- |
| O1 | 契约版本不可变：已发布版本不改写；不兼容变更发布新版本 |
| O2 | 效果诚实：Provider 声明不升级为保证；Unknown 为最保守屏障；默认拒绝重排与消除 |
| O3 | 重试安全：仅契约允许时重试；同 effect key 不同参数拒绝 |
| O4 | 选择显式：多候选无 selector 报歧义；运行时不静默替换显式程序 |
| O5 | 错误完备：错误类型化并区分 OutcomeUnknown；超时不等于未发生 |

## 9. 失败语义

| 拒绝情形 | 触发点 |
| --- | --- |
| 契约版本不匹配 | 注册／绑定／调用 |
| 效果未知却进入优化或重排 | 优化器／Planner |
| Provider 自报 pure 但无评审支撑 | 注册／信任策略 |
| 同 effect key 不同参数 | 去重（执行／接收方） |
| 多候选缺少 selector，或 default_local 未配置 | Invocation 校验 |
| 跨权限域的内容地址缓存命中被复用 | 复用检查（RBIC-3200） |

## 10. 验收标准

1. 契约版本不匹配被拒绝；未知效果不进入优化；Provider 假报 pure 被保守处理（T-04）。
2. 重复调用按契约去重或显式拒绝；同 key 不同参数拒绝；两个相同外部调用不被自动合并（T-03）。
3. selector 歧义报错；显式指定程序不被静默替换。
4. 错误分类映射正确；超时与丢失响应进入 Unknown，不标记成功或未执行。
5. 跨权限缓存命中被拒绝（内容地址不授予读取权限）。
6. TLA+ 编码覆盖契约、EffectSet、RetrySemantics 与 selector（Phase 1 交付物）。

## 11. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | EffectSet 参数化完备性（区域、版本、数量） | RBIC-9000 |
| 2 | 契约演化与兼容规则（语义契约的版本策略） | MAS-3000（Draft） |
| 3 | 跨权限内容寻址去重的存在性泄露与授权边界 | RBIC-5000／MAS-6000 |
| 4 | 非确定性质量 refinement 的可验证条件 | RBIC-3200／RBIC-9000 |
| 5 | 外部命令的保守效果分类库 | MAS-3000（Draft） |

## 12. 对齐记录

**来源**：2026-12-07，与外部 Greenfield 规范 `02-semantics/03-operation-effects.md`、`02-semantics/02-computation.md`（selector 与错误部分）、`rfcs/0002-contracts-and-rewrites.md` 及 RFC-0003（错误类）对齐（材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| OperationContract 字段（contract_id、version、typed I/O/errors、preconditions、guarantees、effects、retry、resources） | 采纳 | §2 |
| Effect 表（Pure／Read／Write／Observe／Acquire-Release／External／Nondeterministic／Unknown） | 采纳 | §3 |
| 效果为参数化集合；pure ≠ 终止或零成本；外部命令默认 Unknown；Provider 自报不自动可信 | 采纳 | §3 |
| RetrySemantics（NeverAfterDispatch／ReceiverDeduplicates／SafeRead／ReconcileBeforeRetry） | 采纳 | §4 |
| effect key 稳定、Attempt 新 ID、dedupe 作用域与保留期 | 采纳 | §4 |
| selector（exact／default_local／best_feasible／all、歧义报错） | 采纳 | §5 |
| 错误类（InvalidInput／Denied／Unavailable／BudgetExceeded／Cancelled／FailedKnown／OutcomeUnknown） | 采纳 | §6 |
| 契约实例（fs.hash／browser.open／media status） | 采纳 | §7 |
| 优化规则 R-01–08 与共享观察 | 不在本文展开 | RBIC-3200（Draft） |
| 三层 IR 与 Plan 记录 | 不在本文展开 | RBIC-3000（Draft） |
| Provider 生命周期与 SDK | 工程层事项 | MAS-3000（Draft） |
