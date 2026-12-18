# RBIC-4100 · Channel 标准（交互、背压与 ArtifactRef）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文展开 RBIC-0001 §2 的 Channel 语义与 RBIC-1000 §7 #5 的流控问题：有向交互通道的记录、顺序与背压、关闭与取消、持久／临时两种投递模式、授权与预算约束，以及流数据与 ArtifactRef 的分离。全部语义为非形式化设计基线；不变量为候选、未证明性质。对齐记录见 §13。

## 1. 职责与范围

**职责**：定义两个计算活动之间持续交互的契约边界——Channel 记录字段、首版拓扑与顺序保证、credit／backpressure、close／error／abort 与取消传播、断线后的 resume 或失败、持久与临时模式的投递语义、Channel 使用所需的授权与预算计量，以及 ArtifactRef 的引用、上传、去重与回收规则。

**边界**：

- Channel 是 RBIC 基础交互抽象，不是 Flow 图边；Stream 是有边界与顺序规则的 Channel 实现类别（RBIC-0001 §2）。本文统一交互契约，不要求所有 Channel 经过网络消息代理。
- Operation 的 Interaction／Cancellation 契约字段归 [RBIC-1200](rbic-1200-operation.md)；Attempt 生命周期与执行许可归 RBIC-4000；跨 Host 路由与 Fabric 归 RBIC-4200。
- 事实事件（Event）的不可变性、投递保证与 Trace 完整性归 RBIC-5000；本文只规定 backpressure 与 overflow 不得静默改变事实事件。
- 授权、预算与 data_egress 判定归 [RBIC-2200](rbic-2200-mandate.md)；资源类型与计量归 RBIC-2100；Artifact 的存储后端与 Vault 文件生命周期归 MAS-7000。
- 协议帧、序列化与 SDK 工程归 MAS-4000；本文不冻结线上格式。

**非目标**：

- 不定义协议帧、压缩、加密算法或传输选型。
- 不承诺跨 Channel 的全局顺序、全局时钟或因果推断。
- 不承诺首版的多生产者合并顺序或端到端 exactly-once processing。
- 不定义 Artifact 存储实现、分块大小或 GC 调度算法。
- 不证明本文不变量。

## 2. Channel 记录

字段：

| 字段 | 内容 | 规则 |
| --- | --- | --- |
| channel_id | 稳定身份 | 唯一；跨 resume 保持不变 |
| producer_identity | 生产者身份 | 首版单生产者；须解析为已知主体身份 |
| consumer_identity | 消费者身份 | 首版单消费者；须解析为已知主体身份 |
| schema_id + version | 载荷模式与版本 | 已发布版本不可变；不兼容变更建立新 Channel 或新版本 |
| capacity_items / capacity_bytes | 容量（条数／字节） | 至少一项有限；两项均纳入账本，不得只按其中一项承诺 |
| ordering | 顺序契约 | 必须显式声明；首版为单 Channel 内按生产者序号的全序 |
| durability | 持久／临时 | 决定 resume 与丢失报告语义（§5） |
| overflow_policy | 溢出策略 | block／reject／coalesce／drop_with_gap；事实事件不得静默丢弃 |
| ack_cursor | 确认游标 | 单调推进；语义（已接收或已处理）由契约声明 |
| cancellation | 取消状态 | 取消请求、原因、epoch 与双方确认分别记录 |
| close / error | 结束状态 | 正常 close 与 error／abort 必须可区分 |

规范规则：

1. 身份、schema 版本、容量、顺序、持久模式与溢出策略在 Channel 建立时确定；运行中不得静默扩大容量或改变顺序承诺。
2. 容量是硬边界而非建议：credit、缓冲与 replay 存储都不得超过所声明的 items／bytes 上限。
3. 每个 Channel 只有一个方向。双向交互由两个有向 Channel 组成（§3.2）。
4. ack_cursor 与生产者序号的作用域是单个 Channel（加生产者代际，见 §5.1）；不得当作跨 Channel 或全局进度。
5. 时间戳不参与顺序判定，也不得由时间戳推断因果（对齐 RBIC-5000 的事件纪律）。

## 3. 顺序、双向交互与背压

### 3.1 首版拓扑与顺序

首版承诺：**单 producer、单 consumer、单 Channel 内有序**。生产者按单调序号发送，消费者按序号观察；消费者要么看到连续前缀，要么看到显式 gap。不得静默重排、复制或合并消息。不同 Channel 之间不承诺任何顺序。

### 3.2 双向交互

双向请求／应答必须建模为**两个有向 Channel**：

```
A --channel_ab--> B
A <--channel_ba-- B
```

两个方向分别拥有独立的容量、credit、ack 与取消状态。规则：

1. 禁止用单个有界 Channel 同时承载两个方向的发送：双方同时等待对方读取会形成循环等待。
2. 请求／应答协议必须保证任一方在等待应答时仍能读取请求方向的 Channel；协议级超时与取消不得省略。
3. 一个方向的失败或取消不自动销毁另一方向；两个方向的生命周期分别记录，除非契约显式声明联合终止。

### 3.3 credit 与 backpressure

1. 默认**有界 credit**：生产者只能在消费者授予的 credit（items／bytes）内发送；未获 credit 时阻塞或按 overflow_policy 拒绝。
2. 禁止无限发送、无限缓冲或隐式丢弃。credit 归还未得确认前，生产者不得假设空间可用。
3. 默认 overflow_policy 为 `block`；`reject` 返回明确错误；`coalesce` 只适用于可合并的状态更新，不得用于事实事件；`drop_with_gap` 必须显式记录并报告丢失范围。
4. Backpressure 可以改变**投递时间**，不得改变事实内容：不得因为消费者慢就把已发生事件合并、改写、重排或静默删除（RBIC-5000）。生产者阻塞所造成的等待时间与占用属于资源成本（§6）。
5. 消费者处理慢不是协议错误；生产者不得通过绕过 credit 或另建旁路 Channel 规避有界性。

## 4. 生命周期、关闭与取消

状态：

| 状态 | 进入条件 | 允许发送 | 允许接收 | 说明 |
| --- | --- | --- | --- | --- |
| Open | 双方授权与容量条件成立 | 是（credit 内） | 是 | 正常交互 |
| Draining | 生产者发起正常 close | 否（结束标记除外） | 是 | 冲刷已接纳数据 |
| Closed | 结束标记被消费且 ack 完成 | 否 | 否 | 正常终态；不表示消费者已处理完全部内容，除非契约声明 |
| Suspended | 传输断开且契约允许 resume | 否 | 否 | 等待恢复；超期或不可恢复转为 Failed |
| Aborting | 任一侧或权威发起 error／abort／cancel | 否 | 有限（已投递数据） | 等待双方确认与资源释放 |
| Failed | 异常终止确认，或 resume 超期 | 否 | 否 | 异常终态；原因须记录 |

规则：

1. **close 是正常结束**：生产者声明不再发送，消费者读完已接纳数据并完成 ack 后进入 Closed。close 不等于放弃未确认数据，也不自动等于消费者已处理完。
2. **error／abort 是异常终止**：必须记录已投递前缀、未确认范围与显式 gap；不得伪装成正常 close。消费者不得把 error 当作干净的 EOF。
3. **取消传播双方**：取消请求携带原因与 epoch，从发起侧传播到对侧及相关执行者；双方停止新发送，未确认的在途投递按契约标记为丢失或 OutcomeUnknown。未能确认终止时，不得声称干净结束。
4. 取消、关闭与实际资源释放分别跟踪：请求已发出、对侧已确认、缓冲与 lease 已回收是三个不同事实。
5. 对已进入 Closed／Failed 的 Channel 再发送必须被拒绝并留痕；重复 close／cancel 幂等或被明确拒绝。

## 5. 断线与恢复

### 5.1 持久模式

持久模式记录：

- 生产者代际 `producer_epoch` 与序号 `sequence`，序号在 `(channel_id, producer_identity, producer_epoch)` 内单调；
- 消费者 ack_cursor（最低未确认位点）及契约声明的已确认范围；
- 有限 replay window（条数／字节／时间，至少一项有限），不超过 Channel 容量与存储预算；
- 接收方按 `(channel_id, producer_epoch, sequence)` 幂等消费，重复投递不得产生重复副作用；
- 去重保留期不得短于 replay window；否则必须显式标注风险。

断线恢复：

1. 在 replay window 内，消费者从 ack_cursor 请求重放；生产者重发未确认范围，消费者幂等消费。
2. 超过 replay window 或无法重放时，必须报告显式 gap（缺失范围与原因），不得伪造连续流；消费者不得把 gap 当作无事件发生。
3. 生产者重启递增 `producer_epoch`；新代际的序号不得与旧代际混为同一顺序历史。
4. resume 必须重新校验授权、预算与容量；断线不延长过期授权，也不恢复已撤销的 Mandate。
5. resume 只恢复投递，不自动恢复外部效果：无法确定的对侧处理结果按 OutcomeUnknown 处理（RBIC-1000 I6）。

### 5.2 临时模式

临时模式不承诺 replay：

1. 断线造成的丢失必须在双方可观察处**显式报告**（至少报告断开事实；已知范围时报告缺失条数或序号区间）。
2. 不得在重连后声称流从未中断；不得用新序号掩盖丢失。
3. 临时模式不因“通常会重连”而获得持久模式的语义；需要恢复的交互必须显式选择持久模式。

### 5.3 恢复契约

| 条件 | 行为 |
| --- | --- |
| 持久模式且在 replay window 内 | 从 ack_cursor resume，幂等重放 |
| 持久模式但超出 replay window | 显式 gap；由上层决定失败或降级，不伪造连续 |
| 临时模式断线 | 报告丢失；按契约失败或重建新 Channel |
| 授权／预算在断线期间失效 | 拒绝 resume，按失败处理 |
| 对侧效果无法确认 | OutcomeUnknown；不自动重试不可逆效果 |

## 6. 授权与预算约束

1. **Channel 使用受 Mandate 约束**：建立、发送、接收与读取均须在有效 Mandate 的权能范围内；Channel 句柄、channel_id 或 ArtifactRef 本身不构成授权。
2. **双方分别授权**：生产者须有向该目的地发送该类数据的权能，消费者须有接收与读取的权能；一方授权不传播到另一方。
3. **预算计量**：网络带宽（Rate）、缓冲与 replay 存储（Capacity）、等待与阻塞时间成本、消息存储与 GC 成本均须计入资源账本；等待时间与占用不得因为“只是等待”而免费。
4. **data_egress**：数据跨越 Scope／Host 边界、或把私有输入发往远端，须显式授权与目的地 allowlist（RBIC-2200 C.data_egress）；加密传输不等于允许传输。
5. 预算不足时按 overflow_policy 阻塞或拒绝，不得静默扩容、旁路记账或借用其他 Channel 的额度。
6. 未授权目的地必须 fail-closed；错误信息不得泄露受限目的地或数据的存在性。

## 7. Artifact 与流数据分离

大块内容不塞入消息流；Channel 只传递轻量消息与 ArtifactRef。Artifact 是有稳定身份的内容产物，不是流的一部分，也不是任意可变路径（RBIC-0001 §2）。

### 7.1 ArtifactRef 字段

| 字段 | 内容 |
| --- | --- |
| artifact_id | 稳定身份 |
| content_digest | 内容摘要（含算法标识） |
| size_bytes | 内容大小 |
| media_type | 媒体类型 |
| schema_id + version | 内容模式与版本（如适用） |
| origin | 产生者身份、相关 Attempt／Invocation／Mandate 引用 |
| retention | 保留策略与到期条件 |
| access_policy | 访问策略引用；不是内嵌授权 |

### 7.2 引用不授权

1. 持有、猜测或观察到 ArtifactRef、摘要或大小**不授予任何读取、写入或转发权限**；每次读取都须按调用者 Mandate 与 access_policy 独立校验。
2. 内容摘要只证明内容身份与完整性，不证明质量、来源可信或验收通过（RBIC-0001 §2）。
3. 引用可被复制，权限不可随引用复制；跨权限域共享引用不得隐式扩大可读范围。
4. 失效或悬空引用必须报错或标记不可用，不得静默解析到其他内容。

### 7.3 上传与原子发布

上传顺序：

1. **先授权**：检查写权能、目的 Scope、大小配额与 data_egress；未授权不得开始传输。
2. **限制大小**：超过声明上限的请求在写入前拒绝，不依赖传输完成后才发现。
3. **分块传输**：每块带完整性校验；失败块可重传，不得拼接未经校验的数据。
4. **完整性验证**：按声明算法核对全量 content_digest；不匹配则拒绝发布。
5. **原子发布**：只有验证通过的完整对象才可见；发布前对象对普通读取者不可读。
6. 取消或失败时清理未完成分块；不得留下可读的半成品，也不得让未完成对象占用无限期存储。

### 7.4 去重与存在性

1. 同一授权域内可按内容地址去重复用存储；复用不改变读取权限，调用者仍须独立授权。
2. 跨权限域去重**不得泄露对象存在性**：不得通过错误码、大小、时序、引用计数或其他可观察差异暴露受限对象；未授权请求按统一方式拒绝。
3. 去重命中不得成为绕过配额、审计或保留策略的通道。

### 7.5 垃圾回收

1. GC 依据引用计数、保留期限与活动 lease 共同判定；三者任一不允许时不得删除。
2. 正在被读取、上传、校验或作为运行中 Channel 目标的活动 lease 必须阻止删除；宁可延迟回收，不得删除在用对象。
3. 删除一个 ArtifactRef 不等于删除共享内容；仍有引用时必须保留内容。
4. Artifact 生命周期与 Vault 文件生命周期相互独立（MAS-7000）；二者的删除与保留策略不得互相隐含。
5. GC 失败或悬空引用必须可诊断，不得静默把引用指向新内容。

## 8. 不变量

以下为候选、未证明；证明义务属 RBIC-9000（Draft）。

| 编号 | 不变量 |
| --- | --- |
| C1 | 有界性：任何 Channel 的缓冲、credit、replay 存储与发送速率均受显式容量／预算约束；不存在无限发送或无限缓冲路径 |
| C2 | 顺序契约：单 Channel 内消费者观察到生产者序号顺序，或显式 gap；不静默重排、复制、合并；跨 Channel 不声称顺序 |
| C3 | 取消完备：取消传播到双方与相关执行者；终止确认或 OutcomeUnknown 必须可区分；未确认时不得声称干净结束 |
| C4 | 引用不授权：Channel 句柄、ArtifactRef、摘要与大小不授予读写权限；访问独立校验，跨权限去重不泄露存在性 |
| C5 | 不可伪造流：close 与 error／abort 可区分；断线、丢失与超出 replay window 的 gap 必须显式报告，不得伪造连续历史 |

## 9. 失败语义

| 拒绝情形 | 触发点 |
| --- | --- |
| 生产者或消费者未授权，或跨边界 egress 不在 allowlist | 建立／发送／接收／resume |
| schema 版本不匹配或不兼容变更 | 建立／消息接收 |
| 发送超出 credit，或容量／预算不足且策略为拒绝 | 发送／入队 |
| 尝试无限缓冲、无限 credit 或旁路记账 | 发送／流控 |
| 事实事件被静默合并、重排或丢弃（无 gap） | overflow／consumer 处理 |
| 对已 Closed／Failed 的 Channel 发送 | 发送 |
| error／abort 被报告为正常 close，或消费者把 error 当作 EOF | 关闭／消费 |
| 取消未传播，或未确认终止即声称完成 | 取消／关闭 |
| resume 超出 replay window 却声称连续，或临时模式丢失未报告 | resume／断线 |
| 持久模式下重复消息产生重复副作用 | 消费／去重 |
| 使用 ArtifactRef 或摘要读取但无权限 | Artifact 读取 |
| 未授权、超限或校验失败的上传被发布 | 上传／发布 |
| 跨权限去重通过错误或可观察差异泄露存在性 | 去重 |
| GC 删除活动 lease 下的对象，或删除仍被引用的共享内容 | GC |

## 10. 验收标准

1. **T-12（两 Host 远程效果丢响应）**：投递确认或上传最终确认丢失时，发送方不得假设成功或未发生；结果进入 OutcomeUnknown，并以幂等键／内容摘要核对；不得产生重复的权威提交或重复发布副作用。
2. **T-13（慢消费者、关闭、双向交互、断线恢复、校验失败、未授权读取、超限上传）**：
   - 慢消费者使生产者在 credit 内阻塞，内存与缓冲有界；不静默丢事实事件。
   - close 与 error／abort 在轨迹中可区分；error 不被当作干净 EOF。
   - 双向交互以两个有向 Channel 运行，双方同时收发不发生死锁。
   - 持久模式在 replay window 内从 ack_cursor 恢复且重复消费无副作用；超窗报告显式 gap。
   - 临时模式断线报告丢失，不伪造连续流。
   - 上传内容摘要不匹配被拒绝且不发布；未完成对象不可读。
   - 未授权读取 Artifact 被拒绝且不泄露存在性；超限上传在写入前被拒绝。
3. trace 检查：序号连续或 gap 显式；取消请求、对侧确认与资源释放分别留痕。
4. 授权检查覆盖建立、发送、接收、resume、读取与外发六个边界；撤销后 resume 被拒绝。
5. TLA+ 编码覆盖 Channel 状态、credit、持久／临时投递、close／error 与 C1–C5（Phase 1 交付物）。
6. 术语一致性检查通过：对照 RBIC-0001，无未登记的新计算抽象进入本文。

## 11. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | 多生产者写同一 Channel 的合并顺序、冲突处理与去重键设计 | RBIC-4100 修订 |
| 2 | 端到端 exactly-once processing 的可实现边界（与外部效果、重试、去重保留期的关系） | RBIC-4000／RBIC-5000 |
| 3 | replay window 的具体数值、按条数／字节／时间的默认值与存储预算的换算 | RBIC-4100 修订／RBIC-2200 |
| 4 | Artifact 跨域复制、跨 Host 迁移与安全去重的存在性泄露边界 | RBIC-4200／RBIC-5000 |
| 5 | 等待与阻塞时间的计量单位及其在预算类别中的落点 | RBIC-2100／RBIC-2200 |
| 6 | Artifact 保留期与 Vault 文件生命周期的冲突裁决 | MAS-7000 |
| 7 | 取消后对侧外部效果的最终核对协议与人工介入边界 | RBIC-4000／RBIC-4200 |
| 8 | 内容地址算法迁移与旧摘要引用的兼容策略 | RBIC-5000／MAS-7000 |

## 12. 相关规范

- [RBIC-0000 · 计算思想宣言](rbic-0000-foundations.md)：原则与非目标。
- [RBIC-0001 · 计算术语体系](rbic-0001-terminology.md)：Channel、Stream、Artifact 与 Event 的冻结语义。
- [RBIC-1000 · 最小计算模型](rbic-1000-computational-model.md)：执行状态、I6 与流控开放问题。
- [RBIC-1200 · Operation 标准](rbic-1200-operation.md)：Interaction／Cancellation 契约字段与错误分类。
- [RBIC-2000 · Scope 标准](rbic-2000-scope.md)：跨 Scope 交互的组织边界。
- [RBIC-2200 · Mandate 标准](rbic-2200-mandate.md)：授权、预算、data_egress 与复检点。
- [RBIC-3000 · Plan 标准](rbic-3000-plan.md)：Par／On 的交互与激活边界。
- RBIC-4000、RBIC-4200、RBIC-5000、RBIC-9000：执行生命周期、分布式组织、事件与观测、形式性质。
- [标准索引](README.md)：编号、状态生命周期与完整登记。

## 13. 对齐记录

**来源**：2026-12-07，与外部 Greenfield 规范 `06-distributed/02-channel-artifact.md`、`02-semantics/04-events-time.md`（投递、反馈与限流部分）对齐；并与本仓库 [RBIC-0001](rbic-0001-terminology.md) §2 Channel 段、[RBIC-1200](rbic-1200-operation.md) 的 Interaction／Cancellation 字段、[RBIC-2200](rbic-2200-mandate.md) 的 data_egress 规则交叉核对。外部材料无规范效力。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| Channel 字段（channel_id、producer／consumer、schema／version、capacity items／bytes、ordering、durability、overflow policy、ack cursor、cancellation、close／error） | 采纳 | §2 |
| 首版单 producer／单 consumer 有序；双向交互用两个有向 Channel 避免死锁 | 采纳 | §3.1、§3.2 |
| 默认有界 credit／backpressure，禁止无限发送 | 采纳 | §3.3 |
| close 为正常结束；error／abort 区分；取消传播双方 | 采纳 | §4 |
| 断线按契约 resume 或失败；不伪造连续流 | 采纳 | §5 |
| 持久模式（序号、ack、有限 replay window、接收方幂等消费、超期 gap 显式） | 采纳 | §5.1 |
| 临时模式断线丢失必须报告 | 采纳 | §5.2 |
| 数据传输计入带宽、费用与时间；禁止未授权外发 | 采纳 | §6 |
| ArtifactRef 字段与“引用不授予读取权限” | 采纳 | §7.1、§7.2 |
| 上传先授权、限大小、分块、完整性校验、原子发布；未完成对象不可读 | 采纳 | §7.3 |
| 内容寻址去重不泄露跨权限域存在性 | 采纳 | §7.4 |
| GC 使用引用、保留期限与活动 lease；与 Vault 生命周期独立 | 采纳 | §7.5 |
| 投递至少一次候选、按 `(source_id, epoch, event_id)` 去重、乱序窗口与 gap 报告 | 部分采纳：Channel 去重键改为 `(channel_id, producer_epoch, sequence)`；事件去重与 watermark 细节不在本文 | §5.1；事件细节 → RBIC-5000 |
| 容量溢出策略 block／reject／coalesce／drop_with_gap；事实事件默认不静默丢弃 | 采纳策略分类；事实事件的默认保护归 RBIC-5000 | §3.3、§9 |
| 取消订阅释放资源，订阅生命周期与定义版本绑定 | 采纳为 Channel 取消与资源释放语义 | §4、§6 |
| 多生产者排序、exactly-once processing 不承诺 | 采纳为规范外延边界与开放问题 | §11 #1、#2 |
| Event envelope 字段、processing_at、State snapshot、watermark | 不在本文展开 | RBIC-5000 |
| 跨 Host 传输、Fabric 路由与远端资源权威 | 不在本文展开 | RBIC-4200 |
| 协议帧、序列化、SDK 与存储后端 | 工程层事项 | MAS-4000、MAS-7000 |

**冲突与裁决**：

1. 外部材料把 Stream 与 Channel 并列描述；本仓库按 RBIC-0001 将 Stream 定为 Channel 实现类别，不视为独立拓扑抽象，也不作为 Flow 图边。
2. 外部材料的“双向 Channel”若被实现为单缓冲双向通道，与本文 §3.2 冲突；裁决为两个有向 Channel 分别记账、分别取消。
3. 外部材料未区分“已接收 ack”与“已处理 ack”；本文要求 ack 语义由契约显式声明，避免把网络确认当作处理完成。
4. 外部材料的 exactly-once 仅作为不承诺项；本文不将其升级为 Channel 保证，只保留幂等消费与去重窗口。

**延期项**：

- 多生产者合并顺序与冲突语义 → §11 #1（RBIC-4100 修订）。
- 端到端 exactly-once → §11 #2（RBIC-4000／RBIC-5000）。
- replay window 数值与存储预算换算 → §11 #3（RBIC-4100 修订／RBIC-2200）。
- Artifact 跨域复制与安全去重 → §11 #4（RBIC-4200／RBIC-5000）。
- 等待时间计量 → §11 #5（RBIC-2100／RBIC-2200）。
- Artifact 与 Vault 生命周期冲突 → §11 #6（MAS-7000）。
