# RBIC-2200 · Mandate 标准（委托、授权与预算）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文展开 [RBIC-1000](rbic-1000-computational-model.md) 的 M 组件：Mandate 记录结构、权能不扩张关系 ⪯、预算记账规则、Resource Grant 与 Execution Permit 的签发链、生命周期与撤销语义。全部语义为非形式化；形式化编码（TLA+）与证明义务属于 Phase 1 交付物与 RBIC-9000（Draft）。本文不变量细化 RBIC-1000 §5 的 I1–I6，同样为候选、未证明性质。
>
> 2026-12-07：与外部 Greenfield 规范资源与 Mandate 章节（`mcbtodo-spec-v0.1.0-draft/02-semantics/05-resource-mandate.md`）、RFC-0003 及威胁模型对齐；并入项与延期项见 §13。

## 1. 职责与范围

**职责**：定义计算委托的完整语义——Mandate 授权什么（A）、允许消耗多少（B）、在什么附加条件下生效（C/L），如何派生、更新、撤销与关闭；以及由它出发的 Resource Grant 与 Execution Permit 的签发和校验规则。下游消费者包括 RBIC-3100（元计算预算派生）与 MAS-6000（权能与安全的工程映射）。

**与 RBIC-1000 的所有权边界**：RBIC-1000 拥有转移骨架（delegate／admit／release／revoke 的前置条件结构）；本文拥有 M 与 L 组件的字段级语义、⪯ 关系与记账规则。两者冲突时，在修订消除出入之前以 RBIC-1000 的转移前置条件为更一般的契约；两份文档同属基线草案，出入必须记入开放问题或以修订解决。

**非目标**：不定义平台强制机制（cgroups、seccomp、namespaces 等，归 MAS-6000 与 Platform 层）；不定义调度或分配策略——策略可替换，语义不可（RBIC-1000 §1 最小性判据）；不证明不变量。

## 2. Mandate 记录

`M = (issuer, subject, I, S, A, B, C, L)`（RBIC-0001 冻结）：

| 字段 | 名称 | 精确语义 |
| --- | --- | --- |
| issuer | 签发者 | 委托签发者的身份；必须是有 Delegation Authority 的已知主体。根委托由根权威签发，**不允许自签发**（M1） |
| subject | 被委托主体 | 接受委托的计算主体：Operation Provider、Planner、Flow 协调者或人类操作者 |
| I | 目标 Intent | 委托所针对的 Intent 引用；delegate 时必须已存在于 I |
| S | 可使用的计算域 | 本委托可用的 Scope 引用集合；子委托的 S ⊆ 父委托的 S（RBIC-1000 §4.2） |
| A | 权能 | 能力谓词集合，回答“允许做什么”（§3）；由正向能力谓词 A⁺ 与显式拒绝 A⁻ 构成，默认拒绝、deny 优先 |
| B | 预算 | 按资源类型表达的预算，回答“允许消耗多少”（§4） |
| C | 约束 | 权能与预算之外的附加执行条件：环境前提、并发上限、数据范围限制；结构化子字段包括 delegation_depth（剩余派生深度）、data_egress（目的 allowlist 与外发量）、approval_requirements（审批要求）等 |
| L | Lifetime | 生效时间窗、期限及撤销条件（含 revocation_epoch 撤销代际计数）；到期是检查时条件而非后台定时器（RBIC-1000 §3.3），执行机制归 MAS-2000（Draft） |

**A／B／C·L 三分**：A 回答“允许做什么”，B 回答“允许消耗多少”，C/L 回答“在什么时间与条件下”。设计文档的示例据此落位：

- “允许某项计算最多申请 8 GiB 内存” → B（内存预算），不是 A。
- “允许读取某个目录” → A（规范路径根上的 fs.read 谓词）。
- “允许进行一次网络请求” → 次数上限属于 B（net.requests ≤ 1）；目标类别属于 A；连接生命周期约束属于 C/L。边界情形见开放问题 #6。
- **审批与数据外发**（C 的常见内容）：审批要求（approval_requirements）绑定定义版本、参数、目的地、预算与期限，任一字段变化使审批失效；严格不可逆操作必须显式审批。数据跨越局部性或 Host 边界（data_egress）须显式授权与目的地 allowlist，默认拒绝；加密传输不等于允许传输。审批与授权由用户／权威作出，Planner 与 Provider 不能替代。

**记录纪律**：

1. MandateId 唯一；核心字段（issuer／subject／I／S／A／B／C／L）签发后不可变，state 是唯一随生命周期变化的字段，每次变化在 T 留痕（M6）。
2. 派生链接：非根委托记录 parent_mandate_id，构成派生链；每个 Mandate 都可回溯到某个根签发者（M1）。
3. 更新不复活：终态委托不能重新激活；更新 = 签发者签发引用旧委托的新 Mandate（§6）。
4. 一次 Execution 固定一个 Mandate 及其有效衰减子委托；多个 Mandate 不得被任意合并（union）拼出更宽权限以规避约束。Provider 的能力／权限 manifest 是请求，不是 grant。

## 3. 权能模型与 ⪯ 关系

### 3.1 能力谓词

A 是**解析后身份**上的类型化能力谓词集合（A⁺ 正向谓词与 A⁻ 显式拒绝），不是词法字符串集合。默认拒绝：没有匹配的正向谓词即拒绝；deny 优先：任一 A⁻ 谓词命中即拒绝，即使存在匹配的 A⁺ 谓词：

| 谓词形式 | 含义 | 身份解析纪律 |
| --- | --- | --- |
| op.invoke(OperationId) | 可调用指定 Operation（版本范围见 RBIC-1200） | Operation 已在 O 注册 |
| fs.read(root) / fs.write(root) | 可在规范路径根内读取／写入 | 规范化路径；词法别名不构成扩张 |
| net.connect(target-class) | 可对目标类别建立连接 | 目标类别由注册表或显式清单解析 |
| effect.emit(EffectClass) | 可产生指定类别的外部副作用 | 效果类别按 Operation 的 Effect 契约（RBIC-0001 §2） |
| delegate.right(capability) | 可再委托指定能力 | 默认无再委托权；P08 |

**规范身份纪律**：所有权能检查作用于解析／规范化后的引用（规范路径、内容摘要、设备与资源域 ID）。允许读取 `/data/a` 不意味着可以经 `/data/a/../b` 读取其外数据：后者规范化为 `/data/b`，在谓词范围之外，检查时即被拒绝。这是 RBIC-0001 §2 路径别名反例的模型级解决。

### 3.2 不扩张关系 ⪯

`A_child ⪯ A_parent` 成立当且仅当：

1. **谓词覆盖**：A_child 的每个谓词在 A_parent 中存在匹配谓词，且范围与参数相等或更窄（目标集合为子集、规范根包含、版本范围收窄）；
2. **委托权单调**：A_child 中标记 delegable 的能力，在 A_parent 中同样可委托；
3. **无隐式生成**：组合、迁移或绑定替换不产生新谓词——P08 的模型级形式。

⪯ 是语义关系而非字符串集合比较。示例：父委托 `fs.read(/data)` 允许子委托 `fs.read(/data/build)`（规范根包含）；但子委托不能借路径别名、符号链接或绑定挂载获得 `fs.read(/)` 或 `fs.read(/etc)`——检查作用于规范身份，词法形式不参与判定。

**Selector 不授权**：S 中 Scope 用作选择器时，解析出的成员只是候选集合（RBIC-0001 §2 Scope）；每个成员的访问仍需独立权能校验，成员关系不产生权限。

**可判定性**：对任意效果谓词的完全语义包含可能不可判定；本标准把 ⪯ 的检查限制在“参数化谓词 + 规范身份包含”的可判定片段内。片段的精确定义、完备性与复杂度讨论属于 RBIC-9000（开放问题 #1）。

## 4. 预算模型与记账

### 4.1 资源类型分类

| 类别 | 示例 | 约束规则 | 适用机制 |
| --- | --- | --- | --- |
| Capacity | 内存、并发执行槽 | 同时预留总量不得超过可分配容量 | 接纳检查（RBIC-1000 §4.4）；容量变化须显式反映 |
| Rate | 带宽、共享链路 | 时间窗口内的用量与并发共享 | 窗口记账；Grant 绑定有效窗口 |
| Consumable | 模型 token、费用、CPU 时间 | 持久累积；预扣与结算 | 非超额不等式（§4.2）、Grant 结算（§4.3） |
| Exclusive | 独占设备、单写者资源 | 单持有者、租约、栅栏 | 租约 + epoch 栅栏；停止未确认不得盲目复用 |
| Topology·Locality | 放置、互联、数据位置、可分性 | 放置与切分可行性；跨边界须显式授权 | 接纳前拓扑校验；不可分割性必须如实表达 |

规则：非超额不等式按类别分别成立（可加总类别用 §4.2 的不等式；Capacity 以并发持有量受限；Rate 以窗口受限）；共享 Scope 不复制容量；单位必须类型化（GiB 与 GB、能量与功率不可混加）；把 24 GiB 与 24 GiB 的两块 GPU 组合起来不能表示单设备 48 GiB 连续内存（除非 Operation 明确支持切分且拓扑契约满足）。预留不等于操作系统强制隔离；容量可能被外部改变；不可控资源按支持级别（§4.4）如实表达，不得夸大保证。

### 4.2 预留不变量（非超额承诺）

对任意委托 m 及其派生链：

`C_spent(m) + B_self_remaining(m) + Σ_i B_child_remaining(child_i) ≤ B(m)`

- delegate 时，子委托预算从父委托的 self-remaining 中**预留**：额度从自身划入子分配，不等式在签发时刻即构造性成立；
- 子委托消耗经派生链接计入父级消耗记录，且**每条 L 条目沿链恰好结算一次，不重复计数**；
- “规划计算与用户计算共享总预算”是本不变量的直接推论：Planner 的委托与任务执行委托是同一根委托下的兄弟或祖孙委托，在根部共享 B。

### 4.3 预留与结算

Resource Authority 以原子事务检查、扣留并发放**有期限的预留**（Grant）：Consumable 按预扣记账，完成或确定停止后按实际消耗结算并归还余额；Rate 按窗口记账；Capacity／Exclusive 按同时持有量记账。执行器在 dispatch 前再次检查权限、租约与资源（§5.4 复检点）。**TTL 到期不等于安全复用**：若 Attempt 结果未知或独占资源的停止无法确认，不得仅因租约到期就重新分配，必须强制隔离／核对，或保守 quarantine（§7，RBIC-1000 I6）。预算剩余不被执行直接消耗——**预算授权请求，Grant 实现授予**（三对象分离，§5）。

### 4.4 耗尽语义

Exhausted 是检查时条件：delegate／admit／release 检查发现 B_self_remaining 不足以覆盖请求时拒绝并标记 Exhausted；模型不假设后台定时器或异步状态推送（RBIC-1000 §3.3）。实际的期限与配额执行机制归 MAS-2000（Draft）与 Platform 层，平台支持等级按 Enforced／Accounted／BestEffort／Unsupported 报告。

**强制级别与 fail-closed**：每个 Grant 携带支持级别（Enforced／Accounted／BestEffort／Unsupported）。严格预算与强制约束只允许建立在 Enforced 级别上；在仅可观测（Accounted）的资源上请求强制约束必须拒绝，不得静默降级；Unsupported 表示不可控，只能按保证级别如实标注。授权、配额与真实强制执行三者必须分别测试。

## 5. Grant 与 Permit 签发链

### 5.1 三对象分离

| 对象 | 精确语义 | 签发／校验权威 |
| --- | --- | --- |
| Mandate | 有权在什么范围内组织计算 | Delegation Authority（Mandate 签发及验证机制） |
| Resource Grant | 已实际授予的资源额度 | Resource Authority（资源域实际控制者） |
| Execution Permit | 允许具体 Attempt 开始执行的许可 | Execution Authority（对应计算协调权威） |

三个对象分别由不同的权威检查和签发；**不能仅依靠一个包含所有字段的 Mandate 文件就让程序获得任意资源和执行权限**（RBIC-0001 §2）。Planner 不是任何对象的签发者或校验者。

### 5.2 签发链

| 阶段 | 动作 | 权威 | 产生对象 |
| --- | --- | --- | --- |
| 1 | submit(i) | Identity／根签发者 | Intent 记录（I） |
| 2 | delegate(m₁ → m₂ → …) | Delegation Authority | Mandate 记录（M，Active）与派生链接 |
| 3 | propose(p \| m) | Planner 自身的委托 | Candidate Plan（P） |
| 4 | admit(p) | Resource Authority | Resource Grant（L）+ Admitted Plan（原子接纳，RBIC-1000 §4.4） |
| 5 | release(a) | Execution Authority | Attempt 记录 + Execution Permit（E） |
| 6 | commit / reclaim | Execution／Resource Authority | Evidence（T）、结算与回收条目（L/T） |

### 5.3 Grant 记录

字段：GrantId、绑定 (PlanId, DomainId, 资源类型, 数量)、来源 MandateId、状态（outstanding／released／reclaimed／expired）。Grant 是 I1（Resource Conservation）的记账单位：`Σ outstanding grants(d) ≤ capacity(d)` 恒成立；任何导致超额承诺的 admit 被原子拒绝（RBIC-1000 §4.4）。

### 5.4 Execution Permit 记录

字段：PermitId、绑定 (AttemptId, epoch 栅栏值)、来源 (PlanId, MandateId, 覆盖的 Grant 集合)、Mandate 撤销 epoch、有效窗口。执行器在启动时出示 Permit；Execution Authority 校验 epoch 栅栏与撤销 epoch，并拒绝过期、重复或旧 epoch 许可（RBIC-1000 §4.7）。**Permit 不携带资源额度**——额度在 Grant；Permit 只回答“该 Attempt 是否被允许开始”。

**复检点**：授权与资源检查在 plan（propose／admit）、dispatch（release）、远端 admission 与敏感 Artifact 读取／外发等边界复检；执行权威位于 owner，远端资源权威独立复核，二者不得相互替代。若外部接收系统不支持栅栏或幂等，不得声称外部效果受保护——按未知结果与保守默认处理（RBIC-1000 I6）。

## 6. 生命周期状态机

### 6.1 状态转移边

| 当前状态 | 触发 | 下一状态 | 说明 |
| --- | --- | --- | --- |
| Issued | 生效条件满足（起始时间到达、前提成立） | Active | 延迟生效的委托经过 Issued；即时生效者在签发时即为 Active |
| Active | 检查时条件：预算不足以覆盖任何进一步请求 | Exhausted | 非活跃但非撤销（§6.3） |
| Active | 检查时条件：超过有效期限 | Expired | 同上 |
| Issued / Active | revoke（具撤销权，RBIC-1000 §4.8） | Revoked | 终态 |
| 任意非终态 | 全部子委托与 Attempt 已结算回收，或显式关闭 | Closed | 终态；正常退出路径 |

终态：Revoked、Closed。Exhausted／Expired 是**非活跃但可更新**的状态：更新 = 签发者签发引用旧委托的新 Mandate；旧记录保持不可变（M6）。模型中不存在复活操作。

### 6.2 各状态对转移的效果

| 状态 | delegate | propose | admit | release | 已运行的 Attempt |
| --- | --- | --- | --- | --- | --- |
| Active | ✓ | ✓ | ✓ | ✓ | 继续至终态 |
| Issued | ✗（未生效） | ✗ | ✗ | ✗ | — |
| Exhausted / Expired | ✗ | ✗ | ✗ | ✗ | **不中断**：继续至终态，再由 reclaim 结算 |
| Revoked | ✗ | ✗ | ✗（RBIC-1000 §4.8） | ✗ | 同上；取消单独跟踪（§7） |
| Closed | ✗ | ✗ | ✗ | ✗ | 不应存在（Closed 以结算完成为前提） |

### 6.3 非活跃不等于撤销

Exhausted 与 Expired 只阻止新的授权，不改变既有 Grant 与运行中 Attempt 的合法性。这与撤销语义一致：**状态变化阻止新许可，不抹除已发生的计算**（RBIC-0001 §2 Mandate 生命周期段）。

## 7. 撤销、取消与回收

**撤销 epoch**：每次 revoke 递增 Mandate 的 revocation_epoch。子委托与 Execution Permit 记录签发时的 epoch；撤销后，旧 epoch 下的新 admit／release 一律拒绝，派生链上的子委托不再产生新许可。撤销不能撤回已经发生的外部效果。

撤销产生三个必须分别跟踪的事实（RBIC-0001 §2）：

| 事实 | 跟踪载体 | 确认方式 |
| --- | --- | --- |
| 取消请求已发出 | T 事件（revoke 留痕） | Delegation Authority 的动作，即时成立 |
| 实际终止已确认 | observe 终态结果事件（RBIC-1000 §4.6） | 执行器或监督者上报；远程进程不随撤销瞬间停止 |
| 资源回收已完成 | L/T 的 reclaim 条目（RBIC-1000 §4.9） | Attempt 终态 + Grant 关闭 |

**安全规则**：

1. 撤销 Mandate 不意味着任何 Attempt 已被取消；系统不得从撤销推断终止（M5）。
2. 被撤销委托下的 OutcomeUnknown Attempt 仍阻断 reclaim，直至结果被确定——撤销不把未知结果转化为失败或成功（RBIC-1000 I6）。
3. 这对应 mcbtodo 的既有行为先例：派发结果不明时 Daemon 保存 `outcome_unknown` 并保留已占用预算（见[架构说明](../architecture.md)）；模型不授权任何绕过该纪律的重构。
4. 结果未知或独占资源的停止无法确认时，不得仅因租约或 TTL 到期就声称资源安全可复用；由资源权威强制隔离／核对，或保守 quarantine（§4.3）。

## 8. 模型不变量

全部为候选、未证明性质；证明义务属于 RBIC-9000（Draft）。本文不变量细化 RBIC-1000 §5 的 I1–I6：

| 编号 | 不变量 | 细化 |
| --- | --- | --- |
| M1 | 根可溯：每个 Mandate 经派生链接回溯到某个根签发者；自签发被拒绝 | I2（委托链良基性） |
| M2 | 权能不扩张：派生链每步满足 `A_child ⪯ A_parent`（§3.2 可判定片段）；组合与迁移不产生新谓词 | I2 |
| M3 | 预算预留：任意时刻每个委托满足 §4.2 不等式；子委托消耗沿链恰好结算一次 | I1、I2（记账面） |
| M4 | 三对象分离：无有效 Permit 不得 Running；Permit 签发要求 Grant 覆盖与 Active 委托同时成立；Grant 不超域容量 | I3、I1 |
| M5 | 撤销不伪造终止：撤销只阻止新授权；Attempt 终态只能由 observe／commit 确认；OutcomeUnknown 仍阻断 reclaim | I6 |
| M6 | 不可变与不复活：核心字段签发后不可变；终态不可逆；更新是引用旧记录的新记录 | —（新增，支撑 I1–I6 的可审计性） |

## 9. 失败语义汇总

与 RBIC-1000 §4 纪律一致：拒绝不产生状态变化，并在 T 留痕。字段级拒绝情形：

| 拒绝情形 | 触发点 |
| --- | --- |
| 自签发，或签发者无 Delegation Authority | delegate／根签发 |
| 子 Scope ⊄ 父 Scope，或 `A_child ⪯ A_parent` 不成立 | delegate |
| 预算不等式被违反（含子委托预留） | delegate |
| 请求超出 B_self_remaining 且无既有 Grant 覆盖 | admit／release |
| 域容量不足以原子接纳 | admit（RBIC-1000 §4.4） |
| Permit epoch 栅栏过期、重复或与 Attempt 不匹配 | release 校验／commit |
| 对终态 Mandate 的重新激活，或核心字段修改 | 任何写操作 |
| 对 OutcomeUnknown Attempt 的 reclaim 请求 | reclaim（RBIC-1000 §4.9） |
| 拒绝谓词命中（A⁻ 命中），或不存在匹配正向谓词（默认拒绝） | 任何授权检查 |
| 多个 Mandate 合并（union）规避约束 | 授权组合 |
| 撤销 epoch 过期：旧 epoch 下的 admit／release | admit／release 校验 |
| 敏感／不可逆操作无有效审批，或审批绑定字段已变化 | admit／release |
| 数据外发不在 allowlist 内，或跨边界无 egress 授权 | admit／release／敏感读取 |
| 在仅可观测（Accounted）资源上声明严格预算 | Grant 签发／admit |
| Scope 成员关系被当作授权（selector 结果未经独立校验） | 授权检查 |

## 10. 开放问题

| # | 问题 | 归属规范 |
| --- | --- | --- |
| 1 | ⪯ 可判定片段的精确定义、完备性与复杂度；不可判定情形的处理（保守拒绝？） | RBIC-9000 |
| 2 | 两个 Scope 引用同一资源域时的公平性与分配策略（语义／策略边界） | RBIC-2000/2100 |
| 3 | Grant 抢占：Resource Authority 能否从运行中 Attempt 收回额度？最小模型为否；若引入需显式契约与取消语义 | RBIC-4000/4200 |
| 4 | 跨设备生命周期条件与时钟偏移：逻辑序 vs 墙钟时间（仓库既有纪律：时间戳不能独立决定事件身份、排序或冲突胜者） | RBIC-4200／MAS-7000 |
| 5 | 兄弟委托间的预算转移：仅允许经签发者重新预留，不允许子委托间直接转移——待确认并展开 | RBIC-3000 |
| 6 | A/B/C 边界情形：单次调用上限（如最大输出尺寸）属于 Operation 契约的 Resource 需求还是 Mandate 预算 | RBIC-1200 |
| 7 | 审批记录的持久化、绑定 schema 与重放／撤销语义 | RBIC-4000／MAS-6000 |
| 8 | 权威恢复与人工核对操作的授权细节（外部 RFC-0003 待确认项） | RBIC-4200 |
| 9 | 外部接收者不支持栅栏时的去重策略与“效果受保护”声明边界 | RBIC-4200／RBIC-4000 |

## 11. 验收标准

本草案从 Draft 进入 Accepted 须满足：

1. TLA+ 编码覆盖 M/L 记录模式、⪯ 可判定片段、预留不变量 M3 与签发链（Phase 1 交付物）。
2. §9 每条拒绝路径通过符合性用例；每项不变量 M1–M6 至少完成一次反例搜索。
3. 术语一致性检查通过：对照 RBIC-0001，无未登记的新计算抽象进入本文（§4 规则 3）；能力谓词与资源分类是本文的内部建模词汇，除非登记入 0001，否则不进入术语体系。
4. 第 10 节每个开放问题都有归属规范，且被至少一份下游标准草案引用。
5. 对齐验收覆盖：重叠 Scope 的授权互不传播、并发预留、单位不符、拓扑不符、父子预算、撤销（含 epoch）与未知资源级别；双分配、陈旧租约、重复消息与不支持栅栏接收者的去重分别测试（对应外部规范 T-06 与 RFC-0003 验收）。

## 12. 相关规范

- [RBIC-0000 · 计算思想宣言](rbic-0000-foundations.md)：P03／P08 原则与非目标。
- [RBIC-0001 · 计算术语体系](rbic-0001-terminology.md)：Mandate、Resource Grant、Execution Permit 与生命周期状态的冻结语义。
- [RBIC-1000 · 最小计算模型](rbic-1000-computational-model.md)：本文细化的转移骨架与 I1–I6 不变量陈述。
- [标准索引](README.md)：编号、状态生命周期与完整登记。

## 13. 对齐记录

**来源**：2026-12-07，与外部 Greenfield 规范 `02-semantics/05-resource-mandate.md`、`rfcs/0003-authority-and-failure.md` 及 `07-storage-security/02-security.md` 对齐。该材料无规范效力；下列细节写入本文后成为本仓库语义基线。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| Mandate 字段（allowed_operations／selector／denies／resource_budgets／data_egress／expiry／delegation_depth／approval_requirements／revocation_epoch） | 并入 A⁺／A⁻、B、C（结构化子字段）与 L（revocation_epoch）；不改变 M 元组字段名 | §2、§3、§7 |
| 默认拒绝、deny 优先 | 采纳 | §3.1、§9 |
| 单 Execution 固定一个 Mandate 及衰减子委托；多个 Mandate 不得 union 拼接 | 采纳 | §2 记录纪律 4 |
| 五类资源约束（Capacity／Rate／Consumable／Exclusive／Topology·Locality） | 采纳，替换原两类分类 | §4.1 |
| 预扣与结算、有期限预留、dispatch 复检 | 采纳 | §4.3、§5.4 |
| TTL 到期不等于安全复用；未知结果／未确认停止强制隔离或 quarantine | 采纳 | §4.3、§7 |
| 强制级别与 fail-closed；授权、配额、强制执行分别测试 | 采纳 | §4.4 |
| 审批绑定定义／参数／目的地／预算／期限，字段变化即失效 | 采纳为 C.approval_requirements | §2、§9 |
| 数据外发 allowlist；加密传输不等于允许传输 | 采纳为 C.data_egress | §2、§9 |
| 授权复检边界（plan／dispatch／远端 admission／敏感读取与外发） | 采纳 | §5.4 |
| 单 Execution owner、各 Host 独立 allocator、可选 Coordinator | 分布式组织细节，不在本文展开 | RBIC-4200（Draft） |
| 自动 owner failover | 延期；需共识与一致性设计 | RBIC-4200 研究项 |
| 外部接收者不支持栅栏时的保护声明边界 | 采纳原则（不得声称受保护）；去重策略待定 | §5.4、§10 #9 |
| 审批的 UX 与流程编排 | 产品层事项 | MAS-8000（Planned） |
