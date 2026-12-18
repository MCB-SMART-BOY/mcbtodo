# MAS-1000 · Core 与 Kernel 标准（Core & Kernel）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：MAS — mcbtodo Architecture Standards  
> 本文展开宪章 [MAS-0000](mas-0000-charter.md) §2 的 Core 与 Kernel 层：语义库的边界与模块、Kernel 的权威模块与准入规则、概念接口、权威/平台边界、失败语义与符合性验收。语义本身归 RBIC 标准，本文定义工程落点与强制性边界。对齐记录见 §11。

## 1. 职责与范围

**Core**：定义计算的共同语言——RBIC 语义的类型、身份、契约与错误。Core 是纯 Rust 语义库，不拥有任何外部资源控制权，不维护全局可变状态。

**Kernel**：实施最小可信计算规则——权限校验、委托派生、资源接纳、基础计算约束、执行许可、记账与恢复检查。Kernel 是可信状态机与执行门禁，不是整个 daemon，也不拥有整台计算机的权限。

**边界**：

- 语义定义属 RBIC（0001／1000／1200／2000／2100／2200／3000／4000／5000）；本文只决定这些类型与规则在工程中的位置、依赖方向与强制点。
- 存储实现、传输、进程监督、平台机制分别归 MAS-7000／MAS-4000／MAS-2000 与 Platform 层（均为 Planned）。
- Planner、Compiler、Provider、客户端与生态应用不在可信基内（见 §3.2）。

**非目标**：不定义业务状态机；不定义调度策略；不实现 AI 规划；不证明任意程序等价；不承诺跨平台同等强制能力。

## 2. Core：纯语义库

### 2.1 目标模块

| 模块 | 职责 |
| --- | --- |
| `identity` | 稳定身份、类型化引用、版本与 Revision 标识 |
| `intent` | Intent 记录字段、良构性与表达层次（RBIC-1100） |
| `operation` | Operation 契约、EffectSet、RetrySemantics、错误类（RBIC-1200） |
| `scope` | Scope 记录、三种关系、成员表达式类型（RBIC-2000） |
| `resource` | 资源描述、五类约束、单位与保证级别（RBIC-2100） |
| `mandate` | Mandate 记录、A⁺／A⁻、预算结构、生命周期枚举（RBIC-2200） |
| `plan` | Plan 记录、管线类型、绑定与假定（RBIC-3000） |
| `execution` | Execution／步骤／Attempt 记录、冻态词表、Permit 引用（RBIC-4000） |
| `channel` | Channel 记录、ArtifactRef（RBIC-4100） |
| `artifact` | 内容身份与引用、生命周期元数据（RBIC-5000） |
| `evidence` | Evidence／Trace／Ledger 记录类型（RBIC-5000） |
| `error` | 统一错误分类与 retryability（RBIC-1200 §6） |

**命名候选**：目标 crate 名称（`mcbtodo-core` 或 `mcb-core`）按[命名规范](../naming.md)与包名查验后决定；本文以职责名指代，不冻结 crate 名。

### 2.2 Core 规则

1. 只包含纯类型、纯函数与不依赖外部资源的校验辅助；不做权威判定。
2. 不包含 Planner、数据库、AI、操作系统调用或工作流编译器；不维护全局可变状态。
3. 依赖方向：`Core ← Compiler`、`Core ← Runtime`、`Core ← Infra`；Core 不反向依赖，禁止循环 crate 依赖。
4. 类型边界：领域类型避免无意义包装与万能 serde Value；边界解析与内部 typed value 分离。
5. 版本：语义版本、协议版本、包版本、定义 Revision 与执行 ID 相互独立（RBIC-0001 §4 规则 6）；未知 schema／契约版本返回结构化错误。
6. `no_std` 等约束属于研究项，不为未来移植过早牺牲当前开发效率（见 §9 #3）。

### 2.3 Core 与 Kernel 的分野

类型与纯计算在 Core；**决定合法性、签发许可与改变可信账目的判定在 Kernel**。Core 可以提供纯谓词与规范化，但任何"可否执行／可否授予"的权威判定必须由 Kernel 作出。

## 3. Kernel：最小可信计算规则

### 3.1 权威模块

| 模块 | 权威职责 | RBIC 对应 |
| --- | --- | --- |
| `authority` | 校验主体与操作权限：A⁺ 匹配、A⁻ 优先、默认拒绝、selector 独立校验 | RBIC-2200 §3、M4 |
| `delegation` | 校验 Mandate 派生：Scope 子集、预算不等式、`⪯`、深度、撤销 epoch | RBIC-2200 M1–M3 |
| `admission` | 校验资源接纳：容量、单位、拓扑、不可分割性；原子授予、不超发 | RBIC-1000 §4.4、RBIC-2100 R1–R2 |
| `validation` | 校验基础计算约束：类型、效果、权能需求、局部性、未知效果屏障 | RBIC-3000 §4、RBIC-1200 |
| `permit` | 签发与校验 Execution Permit：绑定 (Attempt, epoch/fence)、有效期、撤销 epoch | RBIC-1000 I3、RBIC-4000 E2 |
| `accounting` | 可信资源授予与结算规则：账本合法性、结算键去重、修正追加 | RBIC-2100 R3–R4、RBIC-5000 V7 |
| `recovery` | 故障恢复的不变量检查：由 Trace／Ledger 重建、幂等重放、未知结果阻断 | RBIC-1000 I6、RBIC-4000 E4–E5 |

### 3.2 Kernel 准入规则

> 如果将这一功能交给可替换的第三方组件，是否会破坏系统必须维持的核心安全性或正确性？

| 功能 | 是否属于 Kernel |
| --- | --- |
| Mandate 权能扩张校验 | 是 |
| 资源重复授予检查 | 是 |
| Execution Permit 验证 | 是 |
| 选择 GPU 还是 CPU | 否 |
| AI 任务分解 | 否 |
| Workflow 编译 | 否 |
| 任务管理状态机 | 否 |
| GUI 渲染 | 否 |
| 缓存淘汰策略 | 否 |

规则：

1. Kernel 是可信库，可由多个 Runtime 实例使用；单机不要求唯一中央 Kernel Server（分布式部署见 RBIC-4200）。
2. Kernel 在操作系统实际授予的控制范围内实施约束；不得声称拥有整机权限。
3. Kernel 校验决策但不生成计划：Planner、Compiler、Provider 的输出是待校验输入，不是权威。
4. Provider 只能回报 receipt、失败或 Unknown，不能决定授权或成功（RBIC-1200 §5、RBIC-4000 §6）。
5. 客户端不能自行构造有效 Grant 或 Permit；它们只能由对应权威生成（RBIC-2200 §5）。

## 4. Kernel 概念接口

| 入口 | 输入 → 输出 | 语义 |
| --- | --- | --- |
| `check_authority` | (主体, 操作, 对象, 上下文, Mandate) → 允许／拒绝 | A⁺／A⁻ 与默认拒绝；返回判定，不返回可伪造权能 |
| `derive_mandate` | (父 Mandate, 子请求) → Mandate／拒绝 | ⪯、预算预留、Scope 子集、深度；构造性成立 |
| `validate_plan` | (Plan, 定义快照, live authority) → ValidatedPlan／拒绝 | 类型／效果／权能需求；**不跳过 dispatch 前复检** |
| `admit_resources` | (ValidatedPlan, 资源需求) → Grants／原子拒绝 | 容量与类别规则；原子授予；不超发 |
| `issue_permit` | (Attempt 请求, Mandate, Grants) → Permit／拒绝 | 绑定 epoch/fence 与撤销 epoch；旧栅栏拒绝 |
| `verify_permit` | (Permit, Attempt, epoch) → 有效／拒绝 | 过期、重复、不匹配一律拒绝 |
| `settle` | (Grant, 实际消耗) → 账目条目 | 幂等键去重；修正以 append 表达 |
| `reclaim` | (Attempt, Grants) → 关闭条目／诊断 | 未知结果阻断；重放幂等 |
| `recover` | (Trace, Ledger, 快照) → 重建状态／诊断 | 不变量检查；不一致时拒绝启动相应执行 |

共同要求：类型化错误（code、message、retryability、correlation）；所有改变账目或许可的操作幂等或以 CAS 拒绝；拒绝不产生状态变化并留痕。

## 5. 权威与平台边界

1. **TCB 组成**：Kernel 不是唯一可信基；操作系统、权威存储事务、可信契约注册、必要检查器与平台限制共同构成保证边界。高级优化器与 Planner 不进入 TCB。
2. **平台能力**：严格预算与强制约束只允许建立在 Enforced 级；Accounted／BestEffort／Unsupported 上请求强制必须拒绝，不得静默降级（RBIC-2200 §4.4）。
3. **实现方式**：Linux 可通过 cgroups 等机制实施部分约束；其他平台按适配器与支持矩阵独立声明，不承诺同等控制。
4. **外部效果**：Kernel 只保证其控制的状态机与提交；外部效果依赖接收方机制与假设（RBIC-9000 §2.3）。

## 6. 失败语义

拒绝不产生状态变化，并在 Trace 留痕。

| 情形 | Kernel 结果 |
| --- | --- |
| 无 Active Mandate、deny 命中、无匹配正向谓词 | 拒绝（fail-closed） |
| 子委托扩张（`⪯`、预算、Scope、深度） | 拒绝 |
| 容量不足、单位／拓扑不符、不可分割性冲突 | 原子拒绝，不部分授予 |
| 严格约束在非 Enforced 平台 | 拒绝，不静默降级 |
| stale／重复 Permit、epoch 不匹配 | 拒绝 |
| 重复 commit 相同 (Attempt, Permit) | 幂等返回原证据；冲突结果拒绝 |
| OutcomeUnknown 的 reclaim／自动重试 | 阻断并给出诊断 |
| 恢复发现记录缺失或损坏 | 拒绝启动相应执行，报告损坏，不猜测 |

## 7. 不变量

候选、未证明；证明义务属 [RBIC-9000](rbic-9000-formal-properties.md)，符合性证据归 MAS-9000（Planned）。

| 编号 | 不变量 | 展开 |
| --- | --- | --- |
| K1 | 门禁完备：计划校验、资源接纳、许可签发与结果提交都经 Kernel 规则，Runtime 不得绕过 | RBIC-1000 I3、RBIC-2200 M4、MAS-0000 C1 |
| K2 | 委托不扩张：派生校验覆盖 `⪯`、预算不等式、Scope 子集、深度与撤销 epoch | RBIC-2200 M1–M3 |
| K3 | 接纳原子且不超发：容量检查与授予同一决策，无超额承诺 | RBIC-1000 §4.4、RBIC-2100 R1–R2 |
| K4 | 许可栅栏：Permit 绑定 (Attempt, epoch/fence)；旧栅栏与旧撤销 epoch 拒绝 | RBIC-1000 I3、RBIC-4000 E2 |
| K5 | 记账幂等：结算／回收按幂等键，重放不改变账本 | RBIC-2100 R4、RBIC-5000 V7 |
| K6 | 恢复一致：由 Trace／Ledger 重建满足 K1–K3；未知结果阻断回收与自动重试 | RBIC-1000 I6、RBIC-4000 E4–E5 |

## 8. 验收标准

1. 每个模块的拒绝路径符合性用例：deny 命中、委托扩张、超额接纳、非 Enforced 严格约束、stale fence、重复提交、未知结果回收、恢复不一致。
2. 门禁完备性架构测试：对 Runtime 的每个执行入口注入绕过尝试，必须被拒绝或不可达。
3. 端到端链路：plan → admit → permit → commit／reclaim 一致；失败不产生非法状态。
4. 属性测试：账本幂等、计数不重复、委托链不扩张、许可栅栏单调。
5. 恢复测试：在持久化 intent／发送／receipt／提交各边界注入崩溃，重建后不变量成立。
6. 与 RBIC-9000 性质目录对齐；形式化编码属 Phase 1；所有结论标注证据等级（MAS-9000）。

## 9. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | 单机 Kernel 作为库还是独立进程；多 Runtime 实例的一致性边界 | MAS-1000 修订／MAS-2000 |
| 2 | Kernel 状态的持久化归属：规则在 Kernel、存储实现可替换；崩溃原子性边界 | MAS-7000（Draft） |
| 3 | `no_std`／嵌入式约束是否值得作为研究项 | 研究项 |
| 4 | 第三方 Kernel 实现的符合性与版本协商 | MAS-9000（Planned） |
| 5 | TCB 审计范围与最小化 | MAS-6000（Draft） |
| 6 | 与现有 daemon／worker／workflow 代码的渐进迁移路径 | MAS-2000；架构演进工作流 |

## 10. 相关规范

- [MAS-0000 架构宪章](mas-0000-charter.md)、[标准索引](README.md)。
- RBIC：[1000](rbic-1000-computational-model.md)、[1200](rbic-1200-operation.md)、[2000](rbic-2000-scope.md)、[2100](rbic-2100-resource.md)、[2200](rbic-2200-mandate.md)、[3000](rbic-3000-plan.md)、[4000](rbic-4000-execution.md)、[5000](rbic-5000-observation.md)、[9000](rbic-9000-formal-properties.md)。
- 现有文档：[架构说明](../architecture.md)、[存储与同步模型](../storage-and-sync.md)、[命名规范](../naming.md)。

## 11. 对齐记录

**来源**：2026-12-07，与 Gen IV 设计文档 §21–26、§35–36（Core/Kernel 分离、权威模块、准入规则、签发链）及外部 Greenfield 规范 `04-architecture/01-system.md`、`04-architecture/03-interfaces.md`、`04-architecture/02-rust-workspace.md`、`05-runtime/01-kernel-execution.md`、`07-storage-security/02-security.md`、`10-governance/01-decisions.md` 对齐（外部材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| Core 模块列表（identity／intent／operation／scope／resource／mandate／plan／execution／channel／artifact／evidence／error） | 采纳为目标布局；crate 名称按 naming.md 决定 | §2.1 |
| Core 不含 Planner／DB／AI／OS／工作流编译器；依赖方向 | 采纳 | §2.2 |
| Kernel 七模块（authority／delegation／admission／validation／permit／accounting／recovery） | 采纳 | §3.1 |
| Kernel 准入规则与示例表 | 采纳 | §3.2 |
| Kernel 作为可信库、多 Runtime 使用、非中央 Server | 采纳；分布式细节归 RBIC-4200 | §3.2 |
| Kernel 是可信状态机而非整个 daemon；TCB 含存储事务与平台限制 | 采纳 | §5 |
| 概念接口（Authority::check、ResourceAllocator::reserve、CAS 状态转换） | 采纳为入口语义；不冻结 Rust trait 名 | §4 |
| Provider 回报 receipt／失败／Unknown，不决定授权 | 采纳 | §3.2 |
| 现有 daemon 的 run store 原子领取、outcome_unknown 保留 | 作为实现先例与迁移基线，不声称等价 Kernel | §11、§9 #6 |
| no_std／嵌入式 | 研究项，不前置 | §9 #3 |
