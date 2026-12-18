# RBIC-5000 · Observation 标准（Event、State 与 Evidence/Ledger 记录）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文展开 [RBIC-0001](rbic-0001-terminology.md) §2 的 Observation 与 Artifact／Trace／Evidence／Ledger 守卫，以及 [RBIC-1000](rbic-1000-computational-model.md) 的 T、L 组件记录语义：Event envelope 与局部序、State 快照、Command／Event／State 三分、暂停与激活语义、投递去重与限流、有界观测、Evidence 与 Ledger 记录。全部语义为非形式化基线；形式化编码属 Phase 1，证明义务属 RBIC-9000（Draft）。对齐记录见 §16。

## 1. 职责与范围

**职责**：定义观测面的语义基线——事件如何被标识、排序、投递、去重与激活；状态快照如何绑定版本与时效；Observation 作为有界读取计算需要哪些边界；Evidence 与 Ledger 记录必须绑定什么、禁止混用什么。本文是 RBIC-1000 T 组件（计算轨迹）与 L 组件（资源账本）的字段级与记录语义展开，也是 RBIC-3000 `On` 激活语义、RBIC-2200 账目记录的观测侧依据。

**边界**：

- 资源类型、容量、资源域控制与支持级别归 RBIC-2100；Resource Grant 与 Execution Permit 的签发归 [RBIC-2200](rbic-2200-mandate.md)。本文只定义记录与计量语义，不定义分配策略。
- 执行生命周期、提交协议与 Attempt 状态归 RBIC-4000；本文定义 observe／commit 所产生记录的语义，不重复转移规则。
- Channel 的传输、流控与背压实现归 RBIC-4100；本文定义事件投递的观测语义与溢出策略分类，不定义协议与序列化。
- Plan 的 `On` 表达式、激活策略字段与重入规则归 [RBIC-3000](rbic-3000-plan.md)；本文拥有事件身份、状态判定、去重、激活预算与限流的观测语义。
- 存储引擎、加密、身份认证与访问控制实现归 MAS-6000／MAS-7000；本文只规定实现必须保持的可观察性质。
- Trace 完整性对 Recovery Safety（I6）的证明影响归 RBIC-9000。

**非目标**：不定义传输协议与序列化格式；不冻结保留期、窗口长度或采样率的具体数值；不定义用户解释界面；不证明不变量；不把任何日志、摘要或签名当作业务事实正确性的证明。

## 2. 观测模型与三分

Command、Event、State 回答不同问题，不得互相替代：

| 概念 | 语义 | 示例 | 禁止 |
| --- | --- | --- | --- |
| Command | 请求改变状态的 Operation 调用；可能被拒绝、失败或结果未知 | `media.playback.pause` | 不得因命令被接受就记为事实；不得把命令当事件 |
| Event | 已发生事实的不可变记录；由来源确认 | `media.playback.paused` | 不是请求；不得重写；不得由当前状态差异自动补造 |
| State | 某一 revision 的当前状态投影 | 播放器 `status = Paused` | 不是事件日志；不得当作历史；不得假设全球实时一致 |

规范规则：

1. Command 被接受只表示请求进入执行，不代表效果发生；效果确认走 Event 或 receipt，无法确定时进入 OutcomeUnknown（[RBIC-1000](rbic-1000-computational-model.md) I6）。
2. State 只表示观测到的当前投影。由 State 差异推断事件必须显式声明推断方法与来源，且该推断记录不是来源事实事件（§6）。
3. Event 不可变。更正以追加新事件并引用被更正事件表达，不得覆盖原记录。
4. Trace 是运行历史与诊断轨迹，不构成正确性证明；Evidence 必须绑定具体 claim；Ledger 只记录计量，不是操作系统强制限制机制（[RBIC-0001](rbic-0001-terminology.md) §2）。
5. 事件投递保证、激活去重与外部效果保证是三个独立问题，任一层成立都不蕴含另一层成立（§7）。

观测记录的三个记录面及本文落点：

| 记录面 | 回答的问题 | 本文落点 |
| --- | --- | --- |
| Trace | 实际发生过什么（事件、状态转移、绑定、诊断、拒绝） | §3–§7、§9.1 |
| Evidence | 哪些信息能够支持某个 claim | §9 |
| Ledger | 实际分配和消耗了多少资源 | §10 |

## 3. Event envelope

Event 记录的最小字段：

| 字段 | 名称 | 语义与纪律 |
| --- | --- | --- |
| event_id | 事件身份 | 在 `(source_id, source_epoch)` 作用域内唯一；同一事实的重传必须保持同一身份；不得复用于不同事实 |
| source_id | 观测来源身份 | Provider／适配器／运行实例的稳定身份；是观察来源，不是授权主体 |
| source_epoch | 来源生命周期代际 | 来源重启、身份重建或配置变化使 sequence 语义失效时递增；旧 epoch 的事件仍然有效 |
| sequence | 来源内序号 | 在 `(source_id, source_epoch)` 内严格单调递增；不是全局序；是否连续由来源契约声明 |
| schema_id／version | 事件类型与版本 | 未知 schema 或版本必须结构化拒绝；不得按已知语义静默解释 |
| occurred_at | 事实发生时间 | 可未知；携带时钟域；不用于跨来源排序或因果推断 |
| observed_at | 来源观测时间 | 来源观测并生成记录的时刻；与 occurred_at 可不同；不保证与消费者时钟可比 |
| payload | 事件载荷 | 类型化；大载荷用内容引用；引用携带摘要 |
| causation_id | 直接原因 | 触发该事实的事件／命令／Attempt 身份；第三方来源可未知 |
| correlation_id | 关联活动 | 将同一逻辑活动（激活、Intent、Flow）的事件分组；分组不表示因果顺序 |
| processing_at | 消费者处理时间 | 由消费者记录，不属于来源声明；不得写回来源 envelope 冒充来源时间 |

规则：

1. 重传同一事实必须保持 `(source_id, source_epoch, event_id)` 稳定；无法提供稳定身份的来源必须声明 best-effort 投递及 gap 风险，不得由消费者随机编造身份来"补齐"。
2. 全局记录键为 `(source_id, source_epoch, event_id)`；[RBIC-1000](rbic-1000-computational-model.md) §3.8 的 EventId 采用该复合键的规范化表示，不要求 event_id 在全局唯一。
3. `source_epoch` 递增后 sequence 可以重新开始；消费者不得把新 epoch 的低序号误判为旧 epoch 的回退或重复。
4. 未知 schema／版本：保留原始记录，返回结构化错误；是否隔离（quarantine）由实现声明，但不得按猜测的旧版本语义解释。
5. `occurred_at` 未知是合法状态；`observed_at` 与 `processing_at` 的记录者不同（§4.2），不得互相冒充。
6. 大 payload 使用内容引用并携带摘要；摘要只证明内容身份与完整性，不证明内容满足质量要求（[RBIC-0001](rbic-0001-terminology.md) §2）。
7. 事件不得把"命令意图"包装成既成事实；命令与拒绝使用独立记录类型，只进入 Trace。

## 4. 序号、时间与因果

### 4.1 局部序

1. `sequence` 只在 `(source_id, source_epoch)` 内提供顺序；不同来源、不同 epoch 之间的序号不可比较。
2. 同一 sequence 与同一 event_id 的重放是重复投递，按 §7.2 去重。
3. 同一 sequence 出现不同 event_id 是来源契约冲突：保留双方记录并标记 incident，不得任选其一后继续静默排序。
4. sequence 回退（同一 epoch 内下降）视为来源违约或新 epoch 缺失：拒绝按回退后的顺序处理，报告冲突并留痕。
5. gap 检测依赖来源契约声明的连续性：声明连续时，缺失 sequence 即 gap；不声明连续时，来源必须发出显式 gap 标记。gap 记录区间与原因，**不得重新编号**。
6. 跨来源不存在隐含全序；合并多个来源只能依赖显式因果链接（`causation_id`）或契约声明的 happens-before，不得按时间戳归并。

### 4.2 时间与时钟域

| 时间 | 记录者 | 语义 | 使用限制 |
| --- | --- | --- | --- |
| occurred_at | 来源 | 事实发生时刻；可未知 | 不用于跨来源排序或因果推断；跨时钟域不可直接比较 |
| observed_at | 来源 | 来源观测并记录的时刻 | 与 occurred_at 可不同；不保证与消费者时钟同步 |
| processing_at | 消费者 | 消费者接收／处理的时刻 | 不回写来源 envelope；用于延迟与新鲜度诊断，不用于历史顺序 |

规则：

1. 每个时间戳携带其时钟域／时间源标识（作为时间戳元数据，不新增 envelope 顶层字段）；用时间做窗口或周期计量时必须声明时钟域与可容忍偏移。
2. 时钟偏移使以下推断全部无效：由时间戳先后推断因果；由时间戳相同推断同时；由跨域时间差推断持续时间。
3. 因果只能来自 `causation_id`、契约声明的 happens-before 或权威的顺序记录；`correlation_id` 只表示同组，不表示谁先谁后。
4. 第三方事件可能没有 `causation_id`，这是正常状态；缺失因果不等于无因果，也不授权猜测。
5. 时间戳可以作为"来源声称的时间"进入证据，但其证明力受来源可信度与时钟纪律约束（§9）。

### 4.3 事件时间与处理时间

1. 首版以处理时间触发为主：事件到达并进入 inbox 后按到达顺序处理；该顺序是消费者处理序，不是事实发生序。
2. event-time window／watermark 不在首版冻结（开放问题 #1）；若实现使用，必须声明窗口定义、watermark 生成规则与允许迟到量。
3. 迟到事件策略必须显式选择：窗口内缓冲后按事件时间归位、超窗按新事实追加、标记 late 后拒绝，或声明丢弃并记 gap。**不得静默重排已处理历史**。
4. 处理时间不保证跨消费者一致；不得把 processing_at 当作事实时间写入长期历史。

## 5. State 快照

State snapshot 的最小字段：

| 字段 | 语义 |
| --- | --- |
| object_id | 对象的稳定身份；显示名不构成身份 |
| source_epoch | 快照来源的生命周期代际；与 Event 的 epoch 同一语义 |
| revision | 对象在 `(source, epoch)` 内的版本；单调递增，跨来源不可比 |
| value | 类型化状态值；不内联未授权数据，大值用引用 |
| observed_at | 观测时刻；携带时钟域 |
| freshness | 时效声明：Fresh／Stale／Unknown 及达成年龄或界限；不得静默当作 Fresh |

规则：

1. 快照是某一 revision 的投影，不是事件日志。它可以由 T 重建，但仅当区间内 Trace 完整；存在 gap 时，重建结果不具权威性，必须标记。
2. revision 单调性由来源契约保证；同一 epoch 内 revision 倒退视为来源违约或 epoch 缺失，不得静默接受为"更新"。
3. **Unavailable ≠ 空集，也不等于默认值**。消费者不得用默认值继续依赖该状态的判断。
4. freshness 必须显式；未声明按 Unknown 处理。Stale／Unknown 的快照可以用于诊断，但不得冒充满足时效要求的观测结果。
5. 快照不授予权限、不延长租约、不构成资源预留；使用前按 [RBIC-2200](rbic-2200-mandate.md) §5.4 复检。
6. 多对象 join 必须显式声明所用快照版本与连接语义；不同快照的值不得静默混合（开放问题 #10）。
7. 初始快照不产生跃迁事件；快照的首次建立只是观测基线（§6）。

## 6. 暂停语义与激活模式

### 6.1 Paused 事实

1. `media.playback.paused` 表示来源已确认的、同一对象（同一播放器／会话）的 Playing→Paused 跃迁；来源仅报告"当前状态为 Paused"不构成跃迁确认。
2. 初次订阅或新 `source_epoch` 的首次快照发现 Paused：只更新 State，**不制造事件**。没有观测到跃迁，就没有跃迁事实。
3. 同理，首次发现 Playing 也不产生 started／resumed 事件，除非来源明确报告了一次跃迁。
4. Stopped、退出、焦点丢失、连接中断、缓冲、错误各有自己的状态或事实；原因未确定时不得自动映射为 Paused。无法判定时记录 Unknown 或 gap，不猜测。
5. 断线期间可能发生多次跃迁；重连只提供当前快照。不得补造中间事件，也不得把断线时刻伪造成跃迁时刻；必须声明 gap。
6. 事件 payload 应包含对象／会话身份、from／to 状态（来源提供时）与发生时间；来源未确认 from 状态时，不得声称"由 Playing 转入"。
7. 同一跃迁的重复上报按 §7.2 去重；Paused→Playing 的恢复跃迁在来源确认时同样产生事件。

### 6.2 激活模式：on 与 when

| 模式 | 语义 | 首版 |
| --- | --- | --- |
| `on EventPattern` | 由事实事件边沿触发；每个事件身份至多一次逻辑激活 | 支持；必须显式书写 |
| `when StatePredicate` + rising_edge | 状态 false→true 的观测边沿触发；初始为 true 不触发 | 支持；必须显式书写 |
| `when StatePredicate` + each_update | 每次状态更新都触发 | 延后；若启用须声明预算与合并规则 |
| `when StatePredicate` + periodic | 周期采样触发 | 延后；须声明周期、预算与限流 |

规则：

1. 首版只支持显式 `on` 与 `when … rising_edge`；不得默许持续高频激活（[RBIC-3000](rbic-3000-plan.md) §2）。
2. `when` 的初始值为 true 时不触发；只有观测到 false→true 的边沿才触发。这与"初始 Paused 不制造事件"是同一条纪律。
3. 状态读取 Unavailable 或 freshness 不足时不得推断边沿；等待下一次有效快照，或声明 gap。
4. 重入、队列容量、溢出等激活策略字段归 [RBIC-3000](rbic-3000-plan.md)；本文定义其观测语义与执行约束（§7.5、§7.6）。

### 6.3 激活身份

1. 逻辑激活 key 为 `(flow_revision, trigger_id, event_identity)`。事件触发时 `event_identity = (source_id, source_epoch, event_id)`；状态边沿触发时使用稳定的 `(object_id, revision, predicate)` 标识。
2. 同一 key 至多产生一个逻辑激活与一个 Execution（细化 [RBIC-3000](rbic-3000-plan.md) P5）。重复投递不重复激活。
3. 定义版本变化产生新的 `flow_revision`，不得沿用旧激活身份"续跑"。
4. 去重保留期不得短于可重放窗口；短于该窗口时必须显式声明重复激活风险（§7.2）。

## 7. 投递、去重、乱序与限流

### 7.1 投递保证

| 来源类型 | 投递候选 | 缺失处理 |
| --- | --- | --- |
| 持久化来源 | 至少一次投递候选（at-least-once） | 消费者去重；不得声称端到端 exactly-once |
| 非持久应用信号 | best-effort | 断线与丢失显式标记 gap／unknown；不得作为严格 claim 的唯一证据 |

规则：

1. 端到端 exactly-once 不被声明。效果层面的"恰好一次"只能由接收方按 [RBIC-1200](rbic-1200-operation.md) 的去重契约实现。
2. 投递保证与外部效果保证独立：收到事件不代表效果已发生；未收到事件也不代表效果未发生（[RBIC-1000](rbic-1000-computational-model.md) I6）。
3. best-effort 信号可以触发提示性行为，但不得单独支撑 Succeeded 或"未执行"的结论。

### 7.2 去重

1. 去重键为 `(source_id, source_epoch, event_id)`；消费者维护已见集合，或在同一权威存储中以唯一约束实现。
2. 同一 key、同一内容：幂等丢弃并计数，不重复激活。
3. 同一 key、不同内容：冲突；保留双方供诊断，标记 incident，不得任选其一继续。
4. 去重保留期不得短于可重放窗口；短于该窗口时，重复投递可能造成重复激活，必须声明风险并在 Trace 中可查。
5. 去重的作用域是消费者／激活域；不隐含跨消费者去重，也不隐含效果去重。

### 7.3 乱序与 gap

1. 同一 `(source_id, source_epoch)` 内按 sequence 顺序处理；乱序到达可在契约声明的窗口内缓存并归位。
2. 超出窗口仍未到达的序号按 gap 处理，不得无限等待；gap 记录覆盖的序号区间、时间范围、检测方式与原因。
3. 跨来源不建立顺序；合并视图必须携带来源与因果信息，禁止仅按时间戳排序。
4. 迟到事件的处置遵循 §4.3 的显式策略；已处理历史不得被静默改写。

### 7.4 激活事务

1. 事件摄取、inbox 写入、激活判定与 outbox 写入按单权威事务设计；崩溃不得产生重复激活或丢失已提交的 outbox。
2. 无法使用单事务时，必须以激活 key 做幂等写入，并在恢复时对账；不得声称分布式 exactly-once。
3. 重复投递在事务层应表现为幂等重放，而不是第二次激活。

### 7.5 反馈环、激活预算与限流

1. 对静态 Reactive Graph 做 SCC 检测；存在环时必须给出反馈警告。
2. 有环定义必须显式声明：激活预算（次数与成本）、最大深度、速率、并发度与队列策略。缺少任一项时拒绝接纳该定义或拒绝激活。
3. 运行时传播 `causation_id`／`correlation_id`；第三方事件可能丢失因果，仍须按 Flow 与主体限流，不得因"因果未知"而放行无限循环。
4. 激活预算计入 Ledger（Rate／Consumable，§10）；预算耗尽时按契约阻塞、拒绝或合并，不得静默持续放大。
5. 取消必须停止后续激活并释放队列与订阅资源；已发生的外部效果不因取消而回滚。

### 7.6 溢出策略

| 策略 | 语义 | 适用 | 约束 |
| --- | --- | --- | --- |
| block | 向上游施加背压，有界等待 | 可回压的来源 | 超时转 reject 或 drop_with_gap；不得无界阻塞 |
| reject | 结构化拒绝，事件不被接纳 | 来源可重试 | 生产者可重试；不得假装已接纳 |
| coalesce | 合并可合并的 State 更新 | 仅状态，不用于事实事件 | 保留最新 revision；必须声明中间状态丢失 |
| drop_with_gap | 丢弃并记录 gap | 非关键遥测或契约明确允许 | 事实事件默认不得静默丢弃；gap 可查询 |

规则：

1. 事实事件（Event）默认不得静默丢弃。遥测与可采样指标可以按声明采样或丢弃，但必须计数并可查询。
2. 溢出策略按订阅／激活声明，属于定义版本的一部分；运行中改变策略产生新 Revision。
3. 安全／状态必要的审计写入失败时，对严格效果 fail-closed（§9.3）；非关键指标可丢弃并计数，避免监控拖垮运行时。

### 7.7 订阅生命周期

1. 订阅绑定定义版本；定义变更产生新订阅，旧订阅的待处理激活按契约排空或取消，不得静默沿用。
2. 取消订阅释放缓冲区、队列与限额；可能丢失的事件记为 gap。
3. 取消订阅不撤回已经发出的外部效果，也不把未确认效果转成失败。

## 8. Observation 作为有界读取计算

**定义**（[RBIC-0001](rbic-0001-terminology.md) §2）：观测是对计算状态的有界读取计算，具有读取边界、时效与读取效果，需经授权，结果进入版本化快照；不得假设全球实时一致，也不是任意状态读取。

### 8.1 观测的最小内容

以下为观测请求与结果必须能够表达的内容，不冻结为存储记录：

| 内容 | 语义 |
| --- | --- |
| observation_id | 观测身份；若观测作为 Operation 的 Invocation，则复用其 Invocation 身份 |
| boundary | 对象集合或谓词、时间范围、采样方式；不得隐含全量扫描 |
| required freshness | 契约要求的最大陈旧度或状态 |
| achieved freshness | 实际达成的时效；不足时结果标记 Stale／Unavailable |
| snapshot binding | `source_id`／`source_epoch`／`revision`／快照版本 |
| method | 读取方式：直接查询、缓存、采样、推导 |
| authorization | 授权决策引用（可脱敏） |
| result | Known(value)／Unavailable(reason)／Denied |
| cost | 本次观测的资源计量（Ledger 条目引用） |

### 8.2 规则

1. **读取边界显式**：对象、谓词、时间范围与采样必须声明；Query 不可用时不得按空集继续（[RBIC-2000](rbic-2000-scope.md) §3.2）。
2. **读取效果显式**：读取可能产生审计日志、配额消耗、缓存／LRU 变化、速率限制或对第三方的可见性。声称"纯读取"必须给出依据；至少，观测成本必须记账。
3. **授权**：按解析后的身份检查权能（[RBIC-2200](rbic-2200-mandate.md) §3.1）；拒绝返回 Denied 并按可见性脱敏，不泄露对象存在性或计数。
4. **时效**：区分要求时效与达成时效；未达成时返回 Stale／Unavailable，由消费者决定是否重读或降级，不得用旧值静默冒充新值。
5. **快照绑定**：结果绑定来源、epoch、revision 与快照版本；不同快照的结果混合必须声明 join 语义。
6. **不授予权限**：快照与观测结果不延长授权、租约或资源有效期；使用前复检（[RBIC-2200](rbic-2200-mandate.md) §5.4）。
7. **有界**：不得建立无界订阅或无界流式读取；采样、配额与时限必须可声明，观测成本计入 Ledger。
8. **可组合**：观测本身可以作为 Operation 被规划与执行（[RBIC-1200](rbic-1200-operation.md) 的 Observe 效果），因此也有自己的 Invocation、Trace 与 Evidence；对观测的观测同样受有界性约束。
9. **观测等价**：哪些差异对用户可见由契约定义；时间与活性是否属于可观察差异，延期至 RBIC-9000（开放问题 #3）。

## 9. Evidence 与 Trace

### 9.1 Trace 与 Evidence 的区别

- **Trace**：事件、状态转移、绑定、诊断与拒绝的 append-only 记录。它回答"实际发生过什么"，但本身不构成正确性证明，也不自动满足任何验收条件。RBIC-1000 的 T 组件是绑定执行身份的 Trace 子集；未绑定任何执行的 gap、订阅与诊断记录可以进入同一 Trace 记录面，但必须标注类型与作用域，不得冒充执行事件。
- **Evidence**：针对某个 claim 的可核验依据，例如 receipt、内容摘要、授权决策、计量报告、已验证的重写前提。它回答"哪些信息支持这个判断"。

规则：

1. 日志行不会自动成为证明；`exit_code = 0` 不能证明整个 Intent 已满足（[RBIC-0001](rbic-0001-terminology.md) §2）。
2. Trace 记录转为 Evidence 必须显式绑定 claim、方法、来源身份与执行身份，不得"因为记录存在"就视为证据。
3. Artifact 的内容摘要只证明内容身份与完整性，不证明质量或验收通过。

### 9.2 Evidence 记录字段

| 字段 | 语义 |
| --- | --- |
| evidence_id | 稳定身份；同一证据重放按身份幂等 |
| claim | 该证据支持的命题与范围：验收规则 V、计量结论、授权决策、摘要匹配、重写前提等 |
| source identity／version | 证据产生者身份与版本；产生者身份不等于可信，信任另行判定 |
| timestamp | 证据产生时间；携带时钟域 |
| execution／attempt | 绑定的 Invocation／Attempt／Permit／epoch 身份；无法绑定时必须说明 |
| method | 证据如何建立：receipt、摘要重算、签名验证、采样计量、独立核对 |
| payload ref | 内容引用与摘要；读取受授权约束 |
| guarantee | 该证据实际支持的保证级别；未知不得升级；枚举不在此冻结（开放问题 #4） |
| integrity metadata | 摘要、签名、签名者身份、签名链、时间戳等；只支撑来源与完整性 |

### 9.3 Evidence 规则

1. Evidence 是 claim 作用域的，不存在"通用证明"产物；同一记录支持不同 claim 时必须分别绑定。
2. 日志与 Trace 不自动成为证明；转换需要方法、来源与绑定，且转换结果本身可被质疑。
3. 签名至多证明来源与完整性，不证明业务事实正确；"谁签的"与"内容是否为真"是两个问题。
4. 缺少 receipt 或可靠核对时进入 OutcomeUnknown；不得声称成功，也不得声称未执行（[RBIC-1000](rbic-1000-computational-model.md) I6）。
5. Evidence 必须绑定验收契约版本、输入引用、执行身份与版本、Artifact 摘要；任一不匹配时拒绝该 claim，并保留证据作为诊断。
6. 修正以追加新证据并引用被修正证据表达；不得覆盖；同一 evidence_id 的重放幂等。
7. **脱敏**：权限拒绝下的 payload 必须按可见性脱敏，但脱敏事实本身要记录（脱敏了什么、依据、授权者）。被脱敏的证据不得支撑依赖被移除内容的 claim；关联查询不得泄露存在性、计数或错误细节。
8. 保留期不短于 claim 与审计所需窗口；遵循数据最小化。高频遥测默认不是 Evidence；保留策略与清理必须可声明。
9. **审计写入失败**：严格效果在缺少必需证据时 fail-closed，不得报告成功；非关键指标可以丢弃并计数，但不得静默丢失审计记录。
10. Evidence 与 Artifact 分离：摘要匹配不是验收通过，Artifact 存在也不是效果已发生。

## 10. Ledger

### 10.1 条目种类与字段

| 条目 | 语义 |
| --- | --- |
| reserve | 预留／授予额度（有期限），对应 Capacity／Rate／Exclusive 的持有 |
| consume | 实际消耗的计量，可累计（Consumable／Rate） |
| settle | 按实际测量结算预留，关闭预留并归还差额 |
| release | 释放未用额度，归还容量或窗口 |
| adjust | 追加修正／冲正，引用原条目，不覆盖 |

字段：

| 字段 | 语义 |
| --- | --- |
| resource_id | 资源类型、资源域与身份；必须类型化 |
| reservation | 预留／租约身份；settle 与 release 引用它 |
| execution | 绑定的 Attempt／Invocation 身份；非执行消耗可为空并说明 |
| unit | 类型化单位；GiB 与 GB、能量与功率不可混加 |
| measurement method | 测量方式：强制计量、记账、自报、采样、推导 |
| period | 计量窗口；Rate 必需，Consumable 可表达起止区间 |
| guarantee | 计量保证级别：Enforced／Accounted／BestEffort／Unsupported（Observed／Unknown 为等价旧称）；不得静默升级 |
| amount | 数量；adjust 可带符号，其余条目非负 |

### 10.2 与 RBIC-1000 L 组件的映射

| 本文条目 | [RBIC-1000](rbic-1000-computational-model.md) §3.7 | 说明 |
| --- | --- | --- |
| reserve | grant | 同一语义：有期限的授予／预留 |
| consume | consume | 同一语义：实际消耗计量 |
| settle | consume 的终结 | 本文细化"按测量结算"，不新增资源语义 |
| release | release | 同一语义：释放未用额度 |
| adjust | —（新增） | 修正条目；不改变原条目 |
| —（转移） | reclaim | Attempt 终态后的回收确认，其记账效果由 settle＋release 组合表达 |

上述映射是命名协调，不产生第二个账本组件；若与 RBIC-1000 的转移前置条件冲突，在修订消除出入前以 RBIC-1000 为更一般的契约。

### 10.3 Ledger 规则

1. Ledger 是 append-only 的；条目不可变，余额由条目派生而不是独立权威字段。不得覆盖或删除已记录条目。
2. **相同结算 key 去重**：结算 key 至少包含 `(execution, resource_id, unit, period, kind)`；同一 key 的重放幂等，不重复计数。key 的精确定义与跨域合并见开放问题 #6。
3. 同一结算 key、不同金额：冲突；记录 incident 并保留双方，不得以"最后一次写入"覆盖。
4. **Capacity 与 Consumable 分开记账**：Capacity 记瞬时持有量，Consumable 记累计支出；两者不得互相转换，也不得用同一余额字段混算。Rate 按 period 窗口记账。
5. 单位必须类型化；单位不符拒绝入账。转换只在声明了换算方法与两端单位时允许。
6. measurement method 与 guarantee 必须可见；严格上限只能建立在 Enforced 级别上；BestEffort／Accounted／Unsupported 的资源不得承诺硬上限（[RBIC-2200](rbic-2200-mandate.md) §4.4）。
7. 实际超额记为 incident：保留全部条目，不静默截断、不回写"修正"掉超额；预算状态与诊断必须反映超额事实。
8. 修正以 adjust 追加并引用原条目；不得追溯改写历史余额。
9. 重放：同一 key 幂等；以新 key 重复结算通过 key 校验与对账发现，不得重复计费。
10. Ledger 不是强制机制；TTL 到期不等于安全复用，quarantine 与回收结果必须在账本中如实反映（[RBIC-2200](rbic-2200-mandate.md) §4.3）。
11. 观测、激活与限流的成本同样记账（Rate／Consumable），以保证 §8 的有界性可审计。

## 11. 不变量

以下均为**候选、未证明**；证明义务属 RBIC-9000（Draft）。编号为本文内部编号，与 RBIC-1000 I1–I6 的细化关系在"细化"列注明。

| 编号 | 不变量 | 细化 |
| --- | --- | --- |
| V1 | 事件身份与不可变：同一 `(source_id, source_epoch, event_id)` 只能对应一个事实内容；重传不改变内容；不同事实不复用身份 | I6（重复消息安全） |
| V2 | 局部序与时钟纪律：sequence 仅在 `(source, epoch)` 内严格单调；时间戳不建立跨来源顺序或因果 | —（新增，支撑 I6 的可重建性） |
| V3 | 历史诚实：初始状态不产生跃迁事件；未观测区间声明 gap／unknown；不补造中间事件；事实事件默认不被静默丢弃 | I6 |
| V4 | 快照绑定：观测结果绑定来源／epoch／revision／快照版本；不可用不等于空集；时效不足显式标记；快照不授予权限 | —（新增） |
| V5 | 三类分离与保证独立：Command≠Event≠State；投递保证≠效果保证；激活去重≠效果去重 | I3、I6 |
| V6 | 证据受 claim 约束：证据绑定 claim、来源身份与版本、执行身份、方法与载荷摘要；日志不自动成为证据；签名不证明业务事实 | I6（可审计性） |
| V7 | 账本可审计：append-only；相同结算 key 幂等；修正追加；Capacity 与 Consumable 分离；超额记 incident 不抹除 | I1、I6 |
| V8 | 观测有界：每次观测有读取边界、时效要求与成本记账；无无界订阅；授权拒绝不泄露 | I5（成本受预算约束） |
| V9 | 激活至多一次：每个被接纳事件至多产生一个逻辑激活与 Execution | P5（RBIC-3000） |

## 12. 失败语义

拒绝不产生状态变化，并在 Trace 留痕；以下为观测与记录面的字段级拒绝情形。

| 拒绝情形 | 触发点 | 处理 |
| --- | --- | --- |
| 未知 schema／版本 | 摄取 | 结构化拒绝或隔离；保留原始记录，不按已知语义解释 |
| 同一去重 key、相同内容 | 摄取／激活 | 幂等丢弃并计数，不重复激活 |
| 同一去重 key、不同内容 | 摄取 | 冲突；保留双方，记 incident，不猜测 |
| sequence 回退（同 epoch） | 摄取 | 拒绝按回退顺序处理；报告来源违约或 epoch 缺失 |
| 超出窗口的 gap | 摄取／激活 | 记录 gap 区间与原因；按声明策略不激活或转 unknown |
| occurred_at 未知或乱序 | 排序／窗口 | 不以时间排序；按 sequence 与声明的迟到策略处理 |
| State 不可用却按空集／默认值继续 | 观测消费 | 拒绝继续依赖；返回 Unavailable |
| freshness 不足 | 观测结果 | 标记 Stale／Unavailable；不得冒充 Fresh |
| 未授权观测 | 观测 | Denied；按可见性脱敏，不泄露存在性或计数 |
| 有环定义缺少激活预算／深度／速率／队列策略 | 定义接纳／激活 | 拒绝接纳或拒绝激活 |
| 事实事件被静默丢弃 | 投递／溢出 | 违规；必须 block／reject／drop_with_gap 并留痕 |
| 取消订阅后仍投递或激活 | 订阅生命周期 | 拒绝；记录可能的 gap |
| 证据与 claim 不匹配（身份、版本、epoch、摘要） | 验收 | 拒绝 claim；证据保留为诊断 |
| 证据 payload 无读取权限 | 证据查询 | 脱敏；不得支撑依赖被移除内容的 claim |
| 严格效果缺少必需证据（审计写入失败） | commit | fail-closed，不报告成功 |
| 单位不符 | Ledger 入账 | 拒绝 |
| 同一结算 key、相同金额 | Ledger 入账 | 幂等，不重复计数 |
| 同一结算 key、不同金额 | Ledger 入账 | 冲突；记 incident，不覆盖 |
| 超额消耗／超额持有 | Ledger 入账 | 记 incident；保留条目，不静默截断 |
| guarantee 未知 | Ledger／Evidence 展示 | 显示 Unknown，不升级为严格保证 |

## 13. 验收标准

本草案从 Draft 进入 Accepted 须满足：

1. **T-05 式事件场景**：初始 Paused 不触发；Playing→Paused 恰产生一个事件；重复消息不重复激活；乱序在窗口内正确归位、超窗报 gap；source 重启后 epoch 递增且 sequence 重置不产生去重误判；断线 gap 显式可查；反馈环有预算与限流，缺少预算的定义被拒绝；溢出按契约处理且事实事件不静默丢弃。
2. **去重与重放**：崩溃后重放同一事件不产生第二次激活；去重保留期短于可重放窗口时风险可见；同一 key 不同内容被拒绝。
3. **观测语义**：Unavailable 与空集严格区分；Stale 被显式标记；Denied 结果脱敏且不泄露计数；观测成本出现在 Ledger；结果携带快照版本。
4. **Evidence**：日志单独存在不能通过验收；证据与执行身份／版本／摘要不匹配时 claim 被拒；仅签名不能证明业务事实；脱敏事实可查且被脱敏内容不能支撑相关 claim。
5. **T-17 式账本与证据场景**：结算重放幂等；单位不符被拒；未知 guarantee 如实显示；证据不匹配被拒；权限拒绝下脱敏且关联查询不泄露。
6. **Capacity／Consumable**：两种账目分开计算；超额产生 incident 且历史条目不被改写；修正只追加。
7. **时钟纪律**：跨来源时间戳不产生顺序或因果；occurred_at 未知可被接受；processing_at 不作为来源时间。
8. **形式化**：TLA+ 编码覆盖 Event envelope、快照绑定、去重与激活身份、Ledger 结算 key 与 V1–V9（Phase 1 交付物）。

## 14. 开放问题

| # | 问题 | 归属规范 |
| --- | --- | --- |
| 1 | event-time window／watermark 的定义、late event 策略与允许迟到量 | RBIC-5000 修订／RBIC-9000 |
| 2 | Trace 保留期、采样与完整性要求，及其对 I6 证明的影响 | RBIC-5000 修订／RBIC-9000 |
| 3 | 观测等价中的时间、活性与性能可观察性 | RBIC-9000 |
| 4 | Evidence guarantee 的取值枚举、信任模型与独立核验级别 | RBIC-9000／MAS-6000 |
| 5 | 脱敏与可验证性的兼容（承诺、零知识、可审计删除） | MAS-6000／RBIC-9000 |
| 6 | 结算 key 的精确定义与跨资源域／跨账本合并规则 | RBIC-2100／RBIC-9000 |
| 7 | 事件 schema 演化、版本兼容与未知字段处理 | RBIC-1200／MAS-3000 |
| 8 | 高频 telemetry 与安全／状态必要 journal 的保留边界 | MAS-7000 |
| 9 | 时钟偏移界限与逻辑时钟的引入条件 | RBIC-4200 |
| 10 | 多来源快照 join 的一致性语义与版本向量 | RBIC-4200／RBIC-9000 |

## 15. 相关规范

- [RBIC-0000 · 计算思想宣言](rbic-0000-foundations.md)：动机、原则与非目标。
- [RBIC-0001 · 计算术语体系](rbic-0001-terminology.md)：Observation、Event、State、Trace、Evidence、Ledger 的冻结语义。
- [RBIC-1000 · 最小计算模型](rbic-1000-computational-model.md)：T／L 组件、observe／commit 转移与 I1–I6。
- [RBIC-1200 · Operation 标准](rbic-1200-operation.md)：Observe 效果、重试与幂等、错误分类。
- [RBIC-2000 · Scope 标准](rbic-2000-scope.md)：解析快照、Unavailable 与空集的区分。
- [RBIC-2200 · Mandate 标准](rbic-2200-mandate.md)：授权、预算、Grant／Permit 与支持级别。
- [RBIC-3000 · Plan 标准](rbic-3000-plan.md)：`On` 表达式、激活策略与 P5。
- [标准索引](README.md)：编号、状态生命周期与完整登记。

## 16. 对齐记录

**来源**：2026-12-07，与外部 Greenfield 规范 `02-semantics/04-events-time.md`、`07-storage-security/03-evidence-ledger.md` 及 `02-semantics/00-model.md` 的 Observation／快照部分对齐。该材料无规范效力；下列裁决写入本文后成为本仓库语义基线。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| Event envelope（event_id、source_id、source_epoch、sequence、schema_id／version、occurred_at 可未知、observed_at、payload、causation_id、correlation_id） | 采纳；processing_at 明确为消费者记录 | §3 |
| 序号在 source＋epoch 内单调而非全局序；时钟偏移不能推断因果 | 采纳 | §4、V2 |
| State snapshot（object_id、source_epoch、revision、value、observed_at、freshness） | 采纳 | §5 |
| Command≠Event≠State；暂停语义；初始 Paused 只更新 State；gap／unknown 不捏造历史 | 采纳 | §2、§6 |
| `on` 与 `when` 激活模式；首版显式 `on` 与 rising_edge | 采纳；each_update／periodic 延后 | §6.2 |
| 至少一次投递候选；非持久信号 best-effort；断线缺失显式标记 | 采纳 | §7.1 |
| 去重键 `(source_id, epoch, event_id)`；去重保留期不短于可重放窗口 | 采纳 | §7.2 |
| 乱序契约窗口或 gap，不无限等待；事件时间 vs 处理时间；迟到策略需声明 | 采纳 | §4.3、§7.3 |
| 激活 key `(flow_revision, trigger_id, event_identity)`；摄取／inbox／激活／outbox 单权威事务 | 采纳 | §6.3、§7.4 |
| 反馈 SCC 警告；激活预算、深度、速率、并发、队列策略；第三方事件仍限流 | 采纳 | §7.5 |
| 溢出 block／reject／coalesce／drop_with_gap；事实事件默认不静默丢弃 | 采纳 | §7.6 |
| 订阅生命周期与定义版本绑定；取消释放资源 | 采纳 | §7.7 |
| Observation 为有界读取（边界、时效、读取效果、授权、版本化快照） | 采纳；细化 RBIC-0001 定义 | §8 |
| Evidence 字段（evidence_id、claim、来源身份／版本、timestamp、execution／attempt、method、payload ref、guarantee、integrity metadata） | 采纳 | §9.2 |
| 日志不自动成为证明；签名只证来源／完整性，不证业务事实 | 采纳 | §9.1、§9.3 |
| Ledger 条目 reserve／consume／settle／release／adjust 与八个字段 | 采纳；与 RBIC-1000 L 组件命名协调 | §10.1、§10.2 |
| 相同结算 key 去重；修正 append 不覆盖；Capacity 与 Consumable 分开；超额记 incident | 采纳 | §10.3、V7 |
| 关键审计写入失败对严格效果 fail-closed；非关键指标可丢弃并计数 | 采纳 | §7.6、§9.3、§12 |
| T-05／T-17 验收场景 | 采纳为 §13 的基线场景 | §13 |
| 用户解释输出（定义与 Plan 版本、Provider 选择、脱敏的 Mandate 决策等） | 不在本文展开；属解释界面与产品语义 | MAS-8000 |
| 外部 INV-01–12 | 已在 RBIC-1000 §5.1 归属映射 | —（不重复登记） |

**冲突与裁决**：

1. **Ledger 条目命名**：RBIC-1000 §3.7 使用 grant／consume／release／reclaim，外部材料使用 reserve／consume／settle／release／adjust。裁决：保留两侧语义并建立映射（§10.2）；`reserve` 与 `grant` 同义，`settle` 是 consume 的结算终结，`adjust` 为新增修正条目；不新增账本组件。冲突时以 RBIC-1000 转移前置条件为更一般契约。
2. **EventId 粒度**：RBIC-1000 §3.8 以 EventId 为 T 的键，本文去重键为三元组。裁决：EventId 定义为 `(source_id, source_epoch, event_id)` 的规范化表示；event_id 只在 `(source_id, source_epoch)` 作用域内唯一，不要求全局唯一；同一 event_id 在不同 epoch 下不视为同一事实。
3. **激活语义归属**：RBIC-3000 §2 定义 `On` 与激活策略字段，§1 又把"事件触发语义"指向本文。裁决：语法、策略字段与重入规则留在 RBIC-3000；事件身份、状态边沿判定、去重、激活预算与限流执行在本文。两份文档不得各自定义一套激活身份。
4. **时间戳纪律**：外部材料与 RBIC-2200 开放问题 #4 一致——时间戳不能独立决定事件身份、排序或冲突胜者。裁决：采纳为跨文档纪律，见 §4 与 V2。
5. **guarantee 同名不同域**：Evidence.guarantee 表示证据支持的保证级别，Ledger.guarantee 表示计量支持级别（Enforced／Accounted／BestEffort／Unsupported）。两者不得互相替代或静默升级。

**延期项**：

| 延期内容 | 归属 |
| --- | --- |
| event-time window／watermark、late event 策略 | RBIC-5000 修订／RBIC-9000 |
| Trace 保留期、采样与完整性证明 | RBIC-5000 修订／RBIC-9000 |
| 观测等价中的时间与活性 | RBIC-9000 |
| Evidence guarantee 枚举与信任模型 | RBIC-9000／MAS-6000 |
| 脱敏与可验证性机制 | MAS-6000 |
| 多来源快照 join 与版本向量 | RBIC-4200 |
| 事件 schema 演化与兼容规则 | RBIC-1200／MAS-3000 |
| telemetry 与审计 journal 的保留边界 | MAS-7000 |
| 时钟偏移界限与逻辑时钟 | RBIC-4200 |
| 用户解释输出 | MAS-8000 |
