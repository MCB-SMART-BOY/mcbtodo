# RBIC-0001 · 计算术语体系（Terminology）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：RBIC — Resource-Bounded Intent Computing  
> 本文冻结基本计算抽象的名称、中文译名与语义边界。形式化定义、数学结构与证明义务由对应展开规范承载；术语冲突以本文为准，修改术语必须修订本标准并同步所有引用文档。
>
> 2026-12-07：与外部 Greenfield 规范术语表（`mcbtodo-spec-v0.1.0-draft/00-foundation/02-glossary.md`）对齐；新增术语、裁决与待并入项见 §6。

## 1. 概念分组

计算体系划分为五组概念：

| 分组 | 概念 | 中文 | 展开规范 |
| --- | --- | --- | --- |
| Purpose · 目的 | Intent | 计算意图 | RBIC-1100（Draft） |
| Purpose · 目的 | Acceptance | 验收条件 | RBIC-1100（Draft）、RBIC-5000（Draft） |
| Means · 手段 | Operation | 计算操作 | RBIC-1200（Draft） |
| Means · 手段 | Invocation | 操作调用 | RBIC-4000（Draft） |
| Means · 手段 | Plan | 计算方案 | RBIC-3000（Draft） |
| Boundary · 边界 | Resource | 计算资源 | RBIC-2100（Draft） |
| Boundary · 边界 | Scope | 计算域 | RBIC-2000（Draft） |
| Boundary · 边界 | Mandate | 计算委托 | RBIC-2200（Draft） |
| Realization · 实现 | Execution | 计算执行 | RBIC-4000（Draft） |
| Realization · 实现 | Attempt | 执行尝试 | RBIC-4000（Draft） |
| Realization · 实现 | Channel | 交互通道 | RBIC-4100（Draft） |
| Observation · 观测 | Artifact | 计算产物 | RBIC-5000（Draft） |
| Observation · 观测 | Trace | 计算轨迹 | RBIC-5000（Draft） |
| Observation · 观测 | Evidence | 验收证据 | RBIC-5000（Draft） |
| Observation · 观测 | Ledger | 资源账本 | RBIC-5000（Draft） |
| Observation · 观测 | Observation | 观测计算 | RBIC-5000（Draft） |

Intent、Scope、Mandate 构成 RBIC 最重要的三个组织抽象；Operation 是计算组合的基本单位。Planner 是一种操作策略，不应被赋予超越上述抽象的特殊权力。

## 2. 核心术语

### 数据模型基础（Entity / Value / Relation / Event / State / Policy）

- **Entity**：具有稳定身份（EntityId）的领域对象；身份与显示名分离，显示名可重名但不构成全局身份。并非所有值都需要独立身份。
- **Value**：类型化数据；可内联或引用 Entity，不自动成为 Resource。
- **Relation**：具有类型、方向及约束的关系；关系类型规定端点与环约束，不是无类型万能边。
- **Event**：已发生事实的不可变记录；不是指令或请求，也不是当前状态。公共事件名（如 `media.playback.paused`）表示事实，命令（如 `pause`）表示请求。
- **State**：某一版本／Revision 的当前状态投影；不是事件日志，可由 Event／Trace 重建。
- **Policy**：授权或选择的声明式判定规则；不是实际资源预留，也不等于强制实施（实施机制归 MAS-6000（Draft））。

### Intent（计算意图）

规定计算必须实现什么结果，并将部分实现决策留给计算运行时的计算起点。非形式化结构 `I = (G, X, C, U, V)`：

| 符号 | 名称 | 含义 |
| --- | --- | --- |
| G | Goal | 计算目标 |
| X | Input | 初始输入及相关状态 |
| C | Constraint | 不允许违反的约束 |
| U | Utility | 用于比较可行方案的偏好或效用 |
| V | Acceptance | 判断目标是否满足的验收规则 |

表达层次与运行时规划自由度：

| 类型 | 示例 | 规划自由度 |
| --- | --- | --- |
| Explicit Intent | 在本机运行 `cargo build` | 低 |
| Constrained Intent | 使用兼容 Rust 工具链构建项目 | 中 |
| Declarative Intent | 获得满足指定测试条件的可运行程序 | 高 |
| Continuous Intent | 持续检测代码变化并维护有效构建 | 随契约而定 |

规范规则：传统 Shell 命令同样可以作为执行方式已经固定的 Intent；但运行时不能因为认为另一种执行方式更快，就擅自替换用户明确指定的程序。

### Operation / Provider / Binding（计算操作／实现者／绑定）

- **Operation**：具有明确计算语义的操作契约。
- **Provider**：Operation 的具体实现者及观察适配提供者；不要求与其他实现使用同一编程语言或二进制接口，只要求满足规定契约；不是授权颁发者。
- **Binding**：将某个 Operation 绑定到具体 Provider 的关系。

Capability 概念不再同时表示软件操作、能力实现和安全授权。Operation 契约中最重要的不是输入输出类型，而是语义契约与效果契约：Semantic（什么条件下满足目标）、Effect（是否改变外部世界）、Determinism（输出是否由已知输入决定）、Retry（什么情况下可以重新执行）、Reuse（什么情况下可以使用已有结果）、Cancellation（中途取消具有什么语义）、Interaction（执行过程中是否需要持续交换信息）、Resource（需要哪些资源及约束）。对副作用和完整依赖未知的普通命令，采用保守的默认语义，不允许由 AI 猜测其纯函数性质。

**Capability（能力声明）**：Provider 在特定环境中声明其能力及适用条件（版本、平台、限制），用于选择与路由；不是权限 token，不能授予权限——权限只来自 Mandate、Resource Grant 与 Execution Permit。Provider 的观察适配与能力声明同样不构成授权。

### Invocation / Execution / Attempt（操作调用／计算执行／执行尝试）

- **Invocation**：使用确定输入对 Operation 的一次逻辑调用。
- **Execution**：Invocation 的实际执行过程，具有独立于 Flow 的基础语义；一个 Invocation 可以直接产生 Execution，也可以由 Flow 组织成多个 Invocation。
- **Attempt**：一次具体执行尝试。Attempt 失败后按 Operation 的重试契约产生新的 Attempt，不得覆盖旧 Attempt 的身份和执行记录。

### Plan / Candidate Plan / Admitted Plan（计算方案／候选方案／已接纳方案）

非形式化结构 `P = (G_O, β, λ, Q, K)`：Invocation 之间的依赖与交互结构、Operation 与 Provider 的绑定、计算活动的执行位置、候选资源需求、调度同步及执行约束（K）。

Planner 可以生成或调整 Plan，但不得自行决定：是否取得远程设备的资源；是否拥有读取用户文件的权限；是否允许某项操作产生外部副作用；某次计算是否已经成功；是否能够绕过用户规定的验收条件。

- **Candidate Plan**：满足已知静态条件的候选方案。
- **Admitted Plan**：已通过相应阶段校验的方案；其具体执行步骤仍需要有效的 Resource Grant 与 Execution Permit。**合法的计划不一定立即可执行。**

### Flow（计算组合定义）

可复用的计算组合定义：以 Invocation、依赖与交互结构表达的计算组合，经解析与绑定形成 Plan 与具体 Invocation。Flow 不是某次执行（执行由 Execution／Attempt 表达）；产品组件名与语义概念在文档中分开表述（产品 `mcbtodo-flow` 与语义 Flow）。Flow 不能绕过 Scope、Mandate 与 Kernel 校验；其编译、版本与运行状态由 RBIC-3000 与 Flow 组件规范展开。

### Resource / Resource Domain / Scope（计算资源／资源域／计算域）

- **Resource**：可用且受约束的计算对象，具有类型、单位、容量或可用量、放置与局部性约束及支持级别；不是单一全局数值（GiB 与 GB、能量与功率不可混加）。约束类别（Capacity／Rate／Consumable／Exclusive／Topology·Locality）与平台支持级别（Enforced／Accounted／BestEffort／Unsupported；Observed／Unknown 为等价旧称，不得静默降级）由 RBIC-2100／2200 与 MAS-6000（Draft）展开。
- **Resource Domain**：硬件资源的分区；真正的资源分配由各资源域的实际控制权威决定。
- **Scope**（全称 ComputeScope，下称 Scope）：具有稳定身份、明确资源引用、拓扑关系和管理策略的逻辑计算组织边界；是组织抽象，不是权限域、执行域或所有者。非形式化结构 `S = (id, R, T, H, P, A_s)`：稳定身份、资源及资源域引用、资源拓扑位置与通信关系、Scope 之间的组织关系、默认资源组织策略、管理权威引用。

  **成员解析**：Scope 的成员由逻辑范围表达式解析——成员集合、引用嵌套、Union／Intersection／Difference／Filter／Query 等集合代数；默认返回叶级成员，`contains` 须显式声明 direct 或 transitive；首版禁止引用环。解析结果可为 Known 或 Unavailable，**不可用不得默认为空集**。成员身份按稳定 ID 去重，排序不属于语义。P 与 A_s 是组织策略与管理权威的引用，不是授权，也不构成资源预留；成员关系本身不产生执行、权限或资源分配。

规范规则：

1. Scope 自身不等于已经获得的资源授权，也不必具有执行进程；可以关联容量限制和默认预算策略，但不能因此被视为资源已经授予。
2. Scope 的组合不能改变资源的物理性质：把分别具有 64 GiB 与 128 GiB 内存的两台设备组合起来，只说明计算域能够组织这些设备提供的资源，不说明其中任意单个普通进程可以直接使用 192 GiB 连续共享内存（P07）。
3. 三种关系不得混为一谈：**Containment**（资源控制上的上下级关系）、**Composition**（多个资源引用组成逻辑计算域）、**Connectivity**（通信、共享和拓扑关系）。资源域的控制结构可以采用严格层次；Scope 的逻辑组合可以采用受约束的有向无环图。
4. 两个 Scope 引用同一物理资源域时，资源的有效授予必须由共同权威检查，不能在两个 Scope 中分别进行无约束分配。

### Mandate / Resource Grant / Execution Permit（计算委托／资源授予／执行许可）

**Mandate**：某个主体在明确目标、计算域、权限和资源预算范围内获得的计算委托。非形式化结构 `M = (issuer, subject, I, S, A, B, C, L)`：签发者、被委托的计算主体、委托所针对的目标、可使用的计算域、允许进行的操作及资源访问、允许消耗或申请的资源预算、额外执行条件、生效时间与期限及撤销条件。

Mandate 是计算委托，不是成员资格（membership）；成员关系不产生授权。默认拒绝与 deny 优先、单次执行固定一个 Mandate 及其衰减子委托、delegation_depth／revocation_epoch／data_egress／approval_requirements 等字段级细化，已由 RBIC-2200（Draft）展开。

三个对象必须分离，分别由不同的权威检查和签发：

| 对象 | 精确语义 |
| --- | --- |
| Mandate | 有权在什么范围内组织计算 |
| Resource Grant | 已实际授予的资源额度 |
| Execution Permit | 允许具体 Attempt 开始执行的许可 |

Mandate 并不天然等于已经完成资源分配：它可以允许某项计算最多申请 8 GiB 内存，但只有 Resource Authority 接受申请并签发 Resource Grant 后，执行器才能真正开始使用对应资源。不能仅依靠一个包含所有字段的 Mandate 文件就让程序获得任意资源和执行权限。

递归委托约束（形式化见 RBIC-2200（Draft）、RBIC-9000（Draft））：

- 对可加总的消耗型资源，预算满足非超额不等式 `C_spent + B_self_remaining + Σ_i B_child_i_remaining ≤ B_parent`；子委托已消耗的资源也必须计入父级消耗记录，并且不能重复结算。
- 权能满足不扩张关系 `A_child ⪯ A_parent`；`⪯` 表示权能不扩张关系，而不是简单的字符串集合比较（路径别名、无限生命周期的远程连接等不构成隐式扩张）。

Mandate 生命周期状态：Issued、Active、Exhausted、Expired、Revoked、Closed。撤销 Mandate 可以阻止新的执行许可签发，但不代表已经运行的远程进程瞬间停止；系统必须单独跟踪取消请求、实际终止及资源回收结果。

### Execution 基础状态词表

Pending（尚未满足执行条件）、Ready（满足依赖条件）、Admitted（资源请求已经接纳）、Prepared（已准备执行环境）、Released（执行权已经释放）、Running（正在执行）、Succeeded（已通过对应验收）、Failed（已确定失败）、Cancelled（按契约确认取消）、OutcomeUnknown（无法确定实际执行结果）。

**OutcomeUnknown 是必须保留的一等语义**：远程 Operation 已经产生外部副作用但协调者没有收到响应时，系统不能自动认为它失败，也不能假设它可以安全重试。该词表继承 mcbtodo 现有 Workflow 的 Attempt Fence 与结果恢复机制（见[架构说明](../architecture.md)、[存储与同步模型](../storage-and-sync.md)）。

### Channel（交互通道）

上升为 RBIC 基础交互抽象、而非 Flow 内部附属功能的持续交互机制：两个计算活动需要持续交互时，并不一定能够用一个简单 DAG 表达。实现类型包括 Byte Stream（兼容传统 Unix Pipe）、Typed Stream、Message Channel、Persistent Queue、Request/Reply、Shared Buffer。RBIC 统一的是交互契约，不强制所有 Channel 都经过网络消息代理。Channel 受 Mandate 和 Resource Budget 约束：缓冲区、网络带宽、消息存储和等待时间都具有实际成本。

Stream（有边界与顺序规则的记录流）是 Channel 的实现类别，不是独立拓扑抽象，也不得当作普通图边。

### Artifact / Trace / Evidence / Ledger（计算产物／计算轨迹／验收证据／资源账本）

| 概念 | 回答的问题 |
| --- | --- |
| Artifact | 产生了什么内容？ |
| Trace | 实际发生过什么？ |
| Evidence | 哪些信息能够支持某个验收判断？ |
| Ledger | 实际分配和消耗了多少资源？ |

不能因为存在一条 `exit_code = 0` 的 Trace 就认为整个 Intent 已经满足；Artifact 的内容摘要只能证明内容身份和完整性，不能自动证明其满足质量要求。Evidence 必须与对应的验收契约、输入、执行身份和版本绑定。

禁止混用：Trace 是运行历史与诊断轨迹，不构成正确性证明；Artifact 是有稳定身份的内容产物，不是任意可变路径；Ledger 只记录计量与账目，不是操作系统强制限制机制；Evidence 是对事实或保证的可核验依据，不是所有日志都可信。

### Observation（观测计算）

观测是对计算状态的有界读取计算：具有读取边界、时效（freshness）与读取效果，需经授权，结果进入版本化快照（不得假设全球实时一致）；不是任意状态读取。运行时的资源、租约与授权在执行前重新验证，不因快照而永久有效。观测等价（哪些差异对用户可见）按契约定义；Trace／Evidence 的采集与校验属于 RBIC-5000（Draft）。

### Planner 与元计算术语

- **Planner**：生成或调整 Plan 的操作策略；本身可以被描述为一个 Operation，拥有自己的 Invocation、Mandate、Execution 和 Trace。
- **Object Computation（对象计算）**：实际执行的计算，如软件编译、模型推理、数据处理。
- **Meta-Computation（元计算）**：资源预测、计算规划、语义分析、优化策略选择等对计算的计算。精确技术描述采用 Resource-Bounded Metacomputation（资源有界的元计算）；Reflexivity 作为设计原则（P05），不意味着程序可以无限制修改自身，也不意味着系统可以自行重写安全机制。
- **Trusted Base Policy（可信基础策略）**：终止元计算递归、实施资源上限的简单确定性策略层。层级划分与递归限制见 RBIC-3100（Draft）。

## 3. Node 的废弃与分解

Node 不再具有 RBIC 核心理论地位，仅保留为网络拓扑中的普通术语。原有 Node 含义分解如下：

| 原有 Node 的含义 | 新抽象 |
| --- | --- |
| 一台物理设备 | Host |
| 一台虚拟机 | Host |
| CPU、GPU、NPU | Resource |
| 硬件资源的分区 | Resource Domain |
| 多设备资源的逻辑组合 | Scope（ComputeScope） |
| 一个进程或容器 | Execution Context |
| 可以独立接收命令的运行实例 | Runtime Instance |
| 工作流中的一个节点 | Step |
| 一次具体计算活动 | Invocation / Execution |
| 管理资源的主体 | Resource Authority |
| 进行优化的主体 | Planner |

### 权威与系统角色

| 角色 | 语义 | 禁止混用 |
| --- | --- | --- |
| Identity Authority | 主体身份与命名空间的权威 | 非任意插件 |
| Delegation Authority | Mandate 签发与校验机制 | 非 Planner |
| Resource Authority | 资源域实际控制者；签发 Resource Grant | 非全局 Planner |
| Execution Authority | 计算协调权威；签发 Execution Permit | 非 Worker 自身 |
| Planner | 生成或调整 Plan 的操作策略 | 非授权颁发者 |
| Kernel | mcbtodo 可信执行核心（校验与接纳规则） | 非操作系统内核 |

Host、Execution Context、Runtime Instance、Step 的语义见上文 Node 分解表。Fabric（跨 Runtime 通信基础设施，非全局调度器）由 RBIC-4200（Draft）与 MAS-2000（Draft）展开。

## 4. 使用规则

1. 理论文档首次出现写“计算域（ComputeScope，下称 Scope）”，此后统一使用 Scope。
2. 中文译名以本文表格为准；跨语言语境以英文原词优先。
3. 新的计算抽象必须先在本文登记名称与语义边界，才能进入其他规范或工程实现。
4. 本文只冻结名称与语义边界；数学结构、状态机与证明义务属于 RBIC-1000、RBIC-2000、RBIC-2200、RBIC-3000、RBIC-4000 等展开规范。
5. Operation 名称表示契约，公共事件名称表示事实；命令或请求不是事件（`media.playback.pause` 是 Operation，`media.playback.paused` 是 Event）。
6. 语义版本、协议版本、包版本、定义 Revision 与执行 ID 是相互独立的概念，不得混用；包与命令命名规则见[命名规范](../naming.md)。
7. 新术语须先证明不能由已有概念表达，并给出语义、反例、所属层与测试，再登记入本文。

## 5. 相关规范

登记索引见[标准索引](README.md)；研究动机与原则见 [RBIC-0000 · 计算思想宣言](rbic-0000-foundations.md)。

## 6. 对齐记录

**来源**：2026-12-07，与外部 Greenfield 规范术语表及语义章节（`mcbtodo-spec-v0.1.0-draft/`）对齐。该材料无规范效力；下列裁决写入本文后成为本仓库术语基线。

| 外部术语 | 裁决 | 落点 |
| --- | --- | --- |
| Entity / Value / Relation / Event / State / Policy | 采纳并登记 | §2 数据模型基础 |
| Capability | 采纳为 Provider 能力声明；明确非权限 token | §2 Operation 段 |
| Provider | 采纳观察适配与非授权颁发者守卫 | §2 Operation 段 |
| Scope | 保留本仓库资源组织边界定义；采纳其集合代数作为成员解析语义，及“非权限域／执行域／所有者”守卫 | §2 Scope 段；解析细节已并入 RBIC-2000（2026-12-07） |
| Mandate | 采纳“非成员资格”守卫；字段细化已并入 RBIC-2200（2026-12-07） | §2 Mandate 段 |
| Resource | 采纳约束类别与支持级别词汇（Observed／Unknown 为等价旧称）；细化已并入 RBIC-2100（2026-12-07） | §2 Resource 段 |
| Observation | 采纳为有界读取计算（时效＋读取效果＋授权＋版本化快照）；细化已并入 RBIC-5000（2026-12-07） | §2 Observation 段 |
| Flow | 采纳为计算组合定义（非执行、非产品名） | §2 Flow 段 |
| Stream | 采纳为 Channel 实现类别 | §2 Channel 段 |
| Trace / Artifact / Ledger / Evidence | 采纳禁止混用守卫 | §2 观测段 |
| Kernel | 采纳可信执行核心定义（非 OS 内核） | §3 权威与系统角色 |
| Fabric | 不在此注册；由 RBIC-4200／MAS-2000 展开 | RBIC-4200（Draft） |
| Vault / Revision | 不在此注册；归存储与同步文档 | [存储与同步模型](../storage-and-sync.md) |
| WorkUnit / Task | 不采纳外部重定义；领域语义以[设计文档](../design.md)与 domain 层为准（WorkUnit = 可计时、可验收的最小管理单元；计算调度单位是 Invocation／Step） | 领域文档 |
| 纯逻辑 Scope（治理型拒绝、无 P／A_s／拓扑） | 不作为 Scope 定义采纳；集合代数并入成员解析；P／A_s 是否移出 Scope 单列列为开放问题 | → RBIC-2000 |
| 十条原则章程（P01–P10 命名与顺序） | 非术语事项；列入后续章程对齐 | RBIC-0000／MAS-0000 修订（待定） |

**并入跟踪**（截至 2026-12-07 全部落地）：

- RBIC-2200：已并入（2026-12-07），见 RBIC-2200 §13 对齐记录。
- RBIC-2000：已并入（2026-12-07）；P／A_s 归属问题留作 RBIC-2000 §10 #1。
- RBIC-2100：已并入（2026-12-07），见 RBIC-2100 §13 对齐记录。
- RBIC-5000：已并入（2026-12-07），见 RBIC-5000 §16 对齐记录。
- RBIC-1200：已并入（2026-12-07），见 RBIC-1200 §12 对齐记录。
