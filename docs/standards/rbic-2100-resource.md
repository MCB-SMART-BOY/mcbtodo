# RBIC-2100 · Resource 标准（资源描述与计量）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文展开 RBIC-0001 §2 的 Resource 与 Resource Domain，以及 RBIC-1000 的 L 组件：资源描述字段、单位类型化、五类约束的计量与预留语义、容量外部变化与不可分割性、保证级别、资源账本条目与结算去重。预算结构与非超额不等式归 RBIC-2200 §4，本文不重复定义；记录持久化与保留策略归 RBIC-5000。全部语义非形式化；形式化编码属 Phase 1，证明义务属 RBIC-9000（Draft）。对齐记录见 §13。

## 1. 职责与范围

**职责**：定义“一个 Resource 如何被描述、如何被计量、在何种权威范围内被预留与结算”，使 Planner、Resource Authority、执行器与 Ledger 对同一资源身份、单位、容量与保证级别取得一致解释。本文是 RBIC-2200 §4 预算模型的资源侧基础：预算回答“允许消耗多少”，本文回答“被消耗的是什么、以什么单位、由谁计量、会计入哪个权威域”。

**边界**：

- 资源类型分类（Capacity／Rate／Consumable／Exclusive／Topology·Locality）与预留规则由本文定义；预算字段、派生预算与非超额不等式仍以 RBIC-2200 §4 为准，本文不重新定义 Mandate 预算。
- Scope 的结构、成员解析与共享域引用归 RBIC-2000；本文只规定“共享 Scope 不复制容量”在资源计量上的后果。
- 资源账本（Ledger）条目的记录格式、证据绑定、保留与隐私语义归 RBIC-5000；本文定义账本必须承载的资源计量字段与结算规则。
- 平台强制机制（cgroups、seccomp、namespaces、GPU 分区、带宽整形等）归 MAS-6000；本文只定义保证级别与 fail-closed 语义，不选型机制。
- 跨 Host 的资源发现、注册与远程分配协议归 RBIC-4200；执行生命周期与租约回收归 RBIC-4000。

**非目标**：不定义调度或分配策略；不冻结资源注册表的传输格式；不证明任何资源不会被超额承诺；不把“已记账”表述为“已被操作系统强制”。

## 2. 资源描述

资源记录描述一个可分配对象，而不是一次具体授予。字段如下（顺序不构成优先级）：

| 字段 | 名称 | 语义 |
| --- | --- | --- |
| resource_id | 资源身份 | 在权威分配域内稳定的规范身份；显示名、路径别名与设备节点名不构成身份。别名必须解析到同一规范 ID |
| owner / authority | 所有者／资源权威 | owner 是资源的所有者或组织归属；authority 是实际控制该资源域并签发 Resource Grant 的 Resource Authority。二者可以不同，但只有 authority 能分配；owner 身份不自动授予分配权 |
| host_id | 宿主 | 资源物理或虚拟放置的 Host 身份。无物理放置的逻辑资源可为空，但必须显式声明 `logical`，不得省略后默认为任意 Host |
| kind | 资源种类 | 注册表中的类型标识（如 `memory`、`cpu.cores`、`gpu.device`、`storage.capacity`、`net.bandwidth`、`energy`、`tokens`）。kind 决定单位、约束类别、可分性与默认保证级别 |
| unit | 单位 | 类型化单位引用（§3）。裸数值不是合法计量 |
| capacity | 容量声明 | 该权威域内可分配的总量，按资源种类与约束类别解释；是带来源与有效期的声明，不是实时测量值 |
| available | 可用量 | 由 Ledger 派生：容量减去未回收预留，并反映已声明的外部变化。不得作为独立权威值重复存储（RBIC-1000 §3.2） |
| topology | 拓扑 | 放置位置、所属资源域路径、互联类别与通信关系；不是无类型标签集合 |
| divisibility | 可分性 | `atomic`（不可切分）、`divisible(granularity)`（最小切分粒度）或 `pooled(contract)`（按显式契约聚合）。未声明时按 `atomic` 处理 |
| locality | 局部性 | 数据位置、亲和性与跨边界条件（本机、机架、区域、设备内）。跨局部性使用不等同于已获授权，仍须 Mandate 与数据外发检查 |
| valid_until | 声明有效期 | capacity／available／topology 等声明的有效期。它不是预留租约的 TTL；过期声明必须重新核验，不得当作仍然有效，也不得默认为零 |
| enforcement | 保证级别 | 每个约束类别上的实际保证等级（§6）。请求者不能提升该等级；Provider 的声明是主张，须由 Resource Authority 证实 |
| provider | 提供者 | 资源提供者及观察适配来源；其能力声明用于选择与观测，不是授权，也不构成资源授予 |

**记录纪律**：

1. `resource_id` 在权威分配域内唯一；跨域引用必须同时携带 `domain_id`，仅有 `resource_id` 不足以判断身份。
2. `capacity` 与 `available` 必须与 `unit` 同一量纲；不同量纲不得放在同一字段或同一求和中。
3. `valid_until` 过期或缺失时，声明进入 `stale／unknown`，消费方必须重新核验；`unknown` 不等于“无限”，也不等于“零”。
4. 同一物理资源的多个别名、逻辑视图或 Scope 引用不得产生多个可分配身份（§8 R1）。
5. 资源记录是描述，不是授权、不是预留、不是 OS 限制。

## 3. 单位类型化

单位是计量语义的一部分，不是显示格式。一个合法计量由 `(dimension, scale, symbol)` 构成，例如：

| 维度 | 合法单位示例 | 禁止的混用 |
| --- | --- | --- |
| 信息量 | B、KB（10³）、KiB（2¹⁰）、MB、MiB、GB、GiB、TB、TiB | 把 GiB 与 GB 当作同一单位直接相加；不声明换算因子就互换 |
| 时间 | s、ms、min、h | 把“每秒”与“每请求”当作同一速率 |
| 功率 | W、kW | 与能量相加或比较 |
| 能量 | J、Wh、kWh | 与功率相加；未声明积分区间就把功率当能量 |
| 计数 | 次、token、请求 | 把离散计数当作可无限细分的连续量；忽略最小量子 |
| 货币 | 注册表定义的货币代码 | 无汇率声明直接跨币种求和 |

规则：

1. **量纲不可混加**：GiB 与 GB 只有在显式换算并记录换算因子后才可比较；能量与功率属于不同量纲，不得相加、相减或直接比较。功率对时间的积分可以产生能量，但必须声明区间、采样方法与误差，不能把瞬时功率读数当累计能量。
2. **换算必须显式**：换算因子来自单位注册表，写入计量记录；不得依赖隐式精度或本地默认值。分配方向的换算保守向下取整，消耗方向的换算保守向上取整，除非契约明确声明另一方向并给出理由。
3. **容量、可用量与授予量同单位**：同一资源的 `capacity`、`available`、Grant 数量与 Ledger 条目必须使用同一 `unit`，或在条目中同时记录原单位、换算因子与目标单位。
4. **速率单位携带窗口**：Rate 的单位必须同时给出时间窗口与突发语义（如 `MiB/s over 1s, burst 32MiB`）；没有窗口的“速率”不是可结算的约束。
5. **类型化优先于数值相等**：`1 GB` 与 `1 GiB` 数值相近但语义不同；系统不得因为数值接近而视为满足。

## 4. 五类约束

每种资源至少声明一个主约束类别，可附加次约束。以下规则定义“计量对象、预留对象与结算对象”；预算的非超额不等式与派生规则以 RBIC-2200 §4.2 为准，本文不重复。

| 类别 | 计量对象 | 预留与结算规则 | 典型例子 |
| --- | --- | --- | --- |
| Capacity | 同时持有的存量 | 接纳时检查 `Σ outstanding + requested ≤ allocatable`；预留按持有量占用，释放或回收后归还；容量变化必须显式反映（§5） | 内存、并发执行槽、显存 |
| Rate | 单位时间窗口内的用量 | 预留绑定有效窗口与突发额度；按窗口记账，不跨窗口自动累积，除非契约声明；共享链路按共同权威的窗口口径计量 | 网络带宽、IOPS、请求速率 |
| Consumable | 持久累积的消耗量 | 预扣（reserve）后按实际消耗（consume）结算；未用额度释放；累计支出与预算剩余分别记账，不得把预扣当最终消耗 | 模型 token、费用、CPU 时间 |
| Exclusive | 单持有者占用 | 单持有者 + 租约 + fencing epoch；同一资源在同一 epoch 至多一个有效持有者；停止未确认时不得因租约到期而复用（RBIC-2200 §4.3） | 独占 GPU、单写者设备、设备队列 |
| Topology·Locality | 放置、互联与数据位置 | 接纳前校验拓扑可行性；切分只在 `divisible` 且 Operation 明确支持切分时成立；跨边界使用须另行授权 | 同机架通信、设备内连续显存、数据本地性 |

规则：

1. **约束类别不可互换**：Exclusive 槽位不能以 Capacity 额度“购买”；Topology 可行性不能用更多内存抵消；单位不同或量纲不同的约束不能合并结算。
2. **多约束同时成立**：一个请求同时命中多个类别时，必须分别满足每个类别的预留条件；任一不满足则整个请求被拒绝，不产生部分授予（RBIC-1000 §4.4）。
3. **Capacity 与 Consumable 分开**：Capacity 是瞬时存量视图，Consumable 是累计流量视图；两者不得互相抵扣，也不得把一次容量预留重复计为已消耗。
4. **预留不是消耗**：reserve 只占用可分配量，consume 才计入实际使用；结算时以实际消耗为准并归还未用部分。
5. **保证级别按约束声明**：同一资源可以在一个约束上 Enforced、在另一个约束上仅 Accounted；请求严格预算时按所涉约束中最弱的保证级别判定（§6）。

## 5. 容量、共享与不可分割性

1. **容量是声明，可能外部变化**：热插拔、其他权威的分配、设备故障、虚拟化层调整都可能改变实际容量。`capacity` 携带 `valid_until` 与来源；接纳与 dispatch 前必须重新核验。容量下降至低于未回收授予之和时，新的接纳被阻止，既有授予不得被静默宣告无效；应记录 incident，并由 Resource Authority 协调回收、迁移或隔离。
2. **共享 Scope 不复制容量**：两个 Scope 引用同一资源域时，容量只在该资源域的权威账本中计一次；Scope 的组合、嵌套或成员解析不产生新容量（RBIC-2000 §6，RBIC-0001 §2 规则 4）。跨 Scope 的有效授予必须由共同权威检查，不得在两个 Scope 中分别做无约束分配。
3. **不可分割性**：GPU A 的 24 GiB 与 GPU B 的 24 GiB 不能满足“单设备连续 48 GiB”的请求，除非 Operation 明确支持切分且拓扑契约满足。`atomic` 资源的容量不能在资源实例之间拼接；`divisible(granularity)` 只能按声明粒度切分；`pooled(contract)` 必须给出聚合与失败语义，且仍不自动产生连续地址空间。
4. **组合不改变物理性质**：Scope 或 Plan 可以把多个资源组织在一起，但不因此产生单进程可用的连续内存、单设备显存或额外带宽（RBIC-0001 §2 规则 2）。
5. **预留不等于 OS 强制隔离**：Grant 是对资源额度的授权与记账，不是 cgroup、seccomp、namespace 或设备隔离本身。一个资源可以被正确记账却未被强制限制；系统不得把“已预留”表述为“已被硬隔离”。真实强制能力与验证归 MAS-6000。
6. **不可控资源如实表达**：无法控制的资源只能按其保证级别标注，不能夸大；若请求依赖硬上限而级别不足，必须拒绝或显式转为软约束，不能静默降级。

## 6. 保证级别与 fail-closed

| 级别 | 语义 | 严格预算／硬约束 |
| --- | --- | --- |
| Enforced | 有可验证机制阻止超额；计量与执行均由权威证实 | 允许 |
| Accounted | 可测量、可记账，但不阻止超额（事后计量） | 不允许声称硬上限；只能按软约束或估计处理，并明确标注 |
| BestEffort | 尽力而为，无硬保证；可能丢失或延迟 | 不允许作为严格预算的依据 |
| Unsupported | 无机制、无可靠计量，或能力未知 | 不得接受严格约束；只能作为声明性约束记录 |

**旧称归一化**：外部材料使用 `Observed`／`Unknown`。本标准裁决其为等价旧称：`Observed ≡ Accounted`，`Unknown ≡ Unsupported`。输入时归一化为现行四级名称；输出必须使用现行名称。归一化不等于升级：`Unknown` 不得被当作 `BestEffort`，`Observed` 不得被当作 `Enforced`。

**fail-closed 规则**：

1. 在 `Accounted`、`BestEffort` 或 `Unsupported` 的资源上请求严格预算或硬约束，必须拒绝，不得静默降级为软约束。
2. 保证级别缺失、无法证实或与声明冲突时，按 `Unsupported` 处理。
3. 严格效果所依赖的 Ledger 写入失败时，必须 fail-closed（拒绝或停止并保留已知状态）；非关键指标可以丢弃并计数，但不得让监控失败拖垮运行时（RBIC-5000 记录语义）。
4. Provider 自报的 `Enforced` 不自动可信；Resource Authority 必须能给出证实来源；无法证实时按较低级别处理。
5. **授权、配额与真实强制执行三者分别测试**：通过授权检查不证明资源被强制限制；记账正确不证明没有超额。

## 7. 资源账本与结算

Ledger 是资源授予与消耗的权威 append-only 记录（RBIC-1000 §3.7）。本文定义其必须承载的资源计量字段；记录身份、证据绑定、保留与隐私语义归 RBIC-5000。

| 字段 | 语义 |
| --- | --- |
| entry_id | 条目唯一身份；不可复用，不以时间戳代替 |
| domain_id | 权威分配域；容量与结算的计数范围 |
| resource_id | 规范资源身份（§2） |
| action | `reserve`、`consume`、`settle`、`release`、`adjust` |
| amount | 类型化数量，必须携带 `unit` |
| unit | 单位引用与换算因子（如发生换算） |
| reservation_id | 关联的 Grant／预留身份；reserve 产生，settle／release 关闭 |
| execution_id / attempt_id | 关联的执行或尝试身份；无法关联时必须显式标注为域级调整 |
| measurement_method | 计量方法（采样、计数器、外部账单、估算）；估算必须标注 |
| period | 计量区间；瞬时容量预留与区间累计消耗使用不同的 period 语义 |
| guarantee | 该条目对应的保证级别（§6） |
| settlement_key | 结算去重键；由 `(domain_id, resource_id, reservation_id, attempt_id, period_end)` 等稳定字段构成，不得仅用墙钟时间 |
| evidence_ref | 支撑该条目的证据引用；无证据的估算必须标注 |

**动作语义**：

| 动作 | 效果 |
| --- | --- |
| reserve | 占用可分配量，形成 outstanding 预留；同一 `reservation_id` 重复提交幂等 |
| consume | 记录实际消耗；Consumable 累计，Capacity 不因 consume 再次扣减 |
| settle | 以实际消耗关闭预留，归还未用额度；按 `settlement_key` 幂等 |
| release | 在已确认停止或确定未使用时归还额度；结果未知时不得 release 独占资源 |
| adjust | 对既有条目的修正或超额补记；append 新条目并引用原条目，不覆盖历史 |

**结算规则**：

1. **同一资源身份在同一权威分配域只计一次容量**（INV-02）：重叠 Scope、别名或逻辑视图不得导致重复计数；跨域引用必须由共同权威核对。
2. **结算幂等**：相同 `settlement_key` 只应用一次；重复消息返回既有结果。键相同但金额、单位或保证级别冲突时，拒绝并记录 incident，不得任选其一。
3. **修正 append**：计量错误、补记与超额通过 `adjust` 追加，保留原条目；实际超额记为 incident，不抹掉记录。
4. **容量与消耗分离**：Capacity 的瞬时预留视图与 Consumable 的累计支出视图分别维护；不得用一次预留冲抵累计消耗，也不得把累计消耗重复计为当前占用。
5. **未知结果不自动释放**：Attempt 结果未知或独占资源停止未确认时，不得仅因 TTL 到期就 release 并重新分配；必须强制隔离、核对或保守 quarantine（RBIC-2200 §4.3、RBIC-1000 I6）。

## 8. 不变量

候选、未证明；证明义务属 RBIC-9000（Draft）。

| 编号 | 不变量 |
| --- | --- |
| R1（INV-02） | 同一资源身份在同一权威分配域只计一次容量；重叠 Scope、别名与逻辑视图不产生第二份可分配量 |
| R2 | 不超额承诺：对每个权威域与约束类别，未回收预留之和不超过可分配量；Capacity 按同时持有量、Rate 按窗口、Consumable 按 RBIC-2200 §4.2 的不等式、Exclusive 按单持有者与 fencing epoch 分别成立 |
| R3 | 保证级别如实：报告级别不超过可证实级别；严格预算只建立在 Enforced 上；旧称归一化不构成升级，也不得静默降级 |
| R4 | 结算幂等：相同结算键至多应用一次；修正以 append 表达；重放不改变账本状态 |
| R5 | 单位与拓扑保真：不同量纲不混加；不可分割资源不被跨实例拼接；聚合与切分遵守声明的粒度与拓扑契约 |

## 9. 失败语义

| 拒绝情形 | 触发点 |
| --- | --- |
| 容量不足，或并发预留将导致超额承诺 | admit／reserve（原子拒绝，不产生部分授予） |
| 单位不符或量纲不可比（GiB vs GB、能量 vs 功率、缺窗口的速率） | 请求解析／接纳检查 |
| 拓扑不符，或把 `atomic` 资源跨实例拼接（24+24 请求 48） | admit 前的拓扑与可分性校验 |
| 未知或不足的保证级别下请求严格预算 | 接纳检查（fail-closed，不静默降级） |
| 资源身份重叠或跨权威重复引用，且无共同权威核对 | admit／结算 |
| 容量声明过期、缺失或与观测冲突 | 接纳／dispatch 前复检 |
| 同一结算键重复且载荷冲突 | 结算 |
| 实际消耗超过预留，或容量下降至低于未回收授予 | 结算／对账（记 incident，不静默抹除） |
| 结果未知或停止未确认时尝试释放独占资源 | release／回收（拒绝或 quarantine） |
| 严格效果所需的 Ledger 写入失败 | 结算／提交（fail-closed） |

## 10. 验收标准

本草案从 Draft 进入 Accepted 须满足：

1. **T-06 覆盖**：重叠 Scope 只计一次容量；并发预留不超额且原子；单位不符被拒绝；拓扑不符（24+24≠48）被拒绝；父子预算共享不重复结算；撤销后新预留被阻止；未知资源级别下的严格请求被拒绝。
2. **容量外部变化**：容量下降至低于未回收授予时，新接纳被阻止、incident 被记录、既有授予不被静默宣告无效。
3. **共享域**：两个 Scope 引用同一资源域时容量不复制；共同权威检查生效。
4. **账本结算**：T-17 的结算重放、单位不符、未知保证子集通过；相同结算键至多应用一次；修正 append；实际超额保留为 incident。
5. **保证级别**：`Observed`／`Unknown` 输入被归一化为 `Accounted`／`Unsupported`；严格请求在非 Enforced 上被拒绝；Provider 自称 Enforced 但无证实时按较低级别处理。
6. **单位性质测试**：量纲错误、换算舍入方向、速率窗口缺失均被拒绝或保守处理。
7. TLA+ 编码覆盖资源记录、五类约束、Ledger 动作与 R1–R5（Phase 1 交付物）。

## 11. 开放问题

| # | 问题 | 归属规范 |
| --- | --- | --- |
| 1 | GPU 显存／算力与能量的实测计量方法、采样误差、按进程／租户归因及共享设备下的分摊 | RBIC-2100 修订／RBIC-5000 |
| 2 | 真实强制机制（cgroups、seccomp、GPU 分区、带宽整形等）的能力边界与验证方法（spike） | MAS-6000 |
| 3 | 资源发现、注册与动态拓扑协议；Provider 声明的信任与证实链 | RBIC-4200 |
| 4 | 单位注册表与换算因子的标准化、精度与舍入规则 | RBIC-2100 修订 |
| 5 | 容量声明与外部变化的观测时效、快照与失效语义 | RBIC-5000 |
| 6 | 保证级别的第三方证实、审计与跨权威互认 | RBIC-9000／MAS-6000 |

## 12. 相关规范

- [RBIC-0001 · 计算术语体系](rbic-0001-terminology.md)：Resource、Resource Domain、Ledger 与保证级别的冻结语义。
- [RBIC-1000 · 最小计算模型](rbic-1000-computational-model.md)：L 组件、admit／reclaim 与 I1–I6。
- [RBIC-2000 · Scope 标准](rbic-2000-scope.md)：共享域、成员解析与容量不复制。
- [RBIC-2200 · Mandate 标准](rbic-2200-mandate.md)：预算分类、非超额不等式、Grant 与 Permit 签发链。
- [RBIC-3000 · Plan 标准](rbic-3000-plan.md)：资源请求的表达与接纳边界。
- [标准索引](README.md)：编号、状态生命周期与完整登记。

## 13. 对齐记录

**来源**：2026-12-07，与外部 Greenfield 规范 `02-semantics/05-resource-mandate.md`（资源描述与五类约束部分）及 `07-storage-security/03-evidence-ledger.md`（Ledger 记录部分）对齐；同时核对 RBIC-2200 §4 与 RBIC-2000 §6。该材料无规范效力；下列裁决写入本文后成为本仓库资源语义基线。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| 资源描述字段（resource_id、owner/authority、host_id、kind、unit、capacity、available、topology、divisibility、locality、valid_until、enforcement、provider） | 采纳为 §2 字段；owner 与 authority 保留为一个字段的两个子引用，明确只有 authority 能分配 | §2 |
| 单位类型化；GiB 与 GB、能量与功率不可混加 | 采纳；补充换算记录、保守舍入与速率窗口要求 | §3 |
| 五类约束（Capacity／Rate／Consumable／Exclusive／Topology·Locality） | 采纳为本文约束分类；预算不等式与派生规则仍归 RBIC-2200 §4，本文只定义计量与预留语义 | §4 |
| 容量可能外部变化 | 采纳；capacity 为带 `valid_until` 的声明，available 为 Ledger 派生投影 | §2、§5 |
| 共享 Scope 不复制容量 | 采纳；容量在权威域计一次，跨 Scope 由共同权威检查 | §5、R1 |
| 24 GiB + 24 GiB ≠ 单设备连续 48 GiB | 采纳为不可分割性与拓扑契约规则 | §5 |
| 预留不等于 OS 强制隔离 | 采纳；授权、配额与真实强制执行分离 | §5、§6 |
| 保证级别：外部 `Enforced / BestEffort / Observed / Unknown` 与本仓库 `Enforced / Accounted / BestEffort / Unsupported` | 裁决：采用现行四级名称；`Observed ≡ Accounted`、`Unknown ≡ Unsupported` 为等价旧称，输入归一化，禁止静默升级或降级 | §6 |
| 严格预算需底层机制及可验证计量 | 采纳为 fail-closed 规则 | §6 |
| Ledger 字段与动作（reserve／consume／settle／release／adjust；resource、reservation、execution、unit、method、period、guarantee、amount） | 采纳；补充 entry_id、domain_id、settlement_key 与 incident 语义；记录格式与保留归 RBIC-5000 | §7 |
| 相同结算 key 去重、修正 append 而非覆盖、超额记 incident | 采纳 | §7、R4 |
| Capacity 瞬时预留与 Consumable 累计支出分开 | 采纳 | §7 |
| T-06 与“授权、配额、强制执行分别测试” | 采纳为验收标准 §10；T-17 的结算重放、单位不符、未知保证子集并入 | §10 |

**冲突处理**：外部材料以 `Observed`／`Unknown` 表示保证级别，RBIC-0001 与 RBIC-2200 已采用 `Accounted`／`Unsupported`。本文不并存两套等级，而是在入口归一化、在出口使用现行名称；任何依赖旧名的实现必须显式映射，不得因名称兼容而放宽严格预算检查。

**延期项**：

| 事项 | 归属 |
| --- | --- |
| 真实强制机制的能力边界与验证（spike） | MAS-6000 |
| GPU／能量等资源的精确实测计量与归因 | RBIC-2100 修订（等待测量研究）／RBIC-5000 |
| 资源发现、注册与动态拓扑协议 | RBIC-4200 |
| 单位注册表标准化与换算精度 | RBIC-2100 修订 |
| 容量声明的观测时效与失效语义 | RBIC-5000 |
| 跨权威重叠域的仲裁与公平性 | RBIC-4200 |
| 账本保留、隐私与证据绑定细节 | RBIC-5000 |
