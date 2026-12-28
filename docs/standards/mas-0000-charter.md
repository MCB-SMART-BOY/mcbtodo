# MAS-0000 · mcbtodo 架构宪章（Architecture Charter）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：MAS — mcbtodo Architecture Standards  
> 本文确立 mcbtodo 的产品定位、职责边界、权威分立、分层结构与演进纪律。产品目标细节以 [设计文档](../design.md) 为准，当前实现边界以 [架构说明](../architecture.md) 与源码及测试为准，验证证据以 [架构验收评估](../architecture-assessment.md) 为准。宪章条款是长期工程约束；与当前实现冲突时，以实现与测试为准，并按 §6 的 RFC 纪律修订。对齐记录见 §9。

## 1. 定位

**mcbtodo 是以 RBIC 为理论基础的个人计算运行时与开放生态**：用户态系统软件（User-space System Software）与计算中间件（Computational Middleware），其上可构建完整的应用生态。

三个项目构成同一思想的不同实现层：

| 项目 | 定位 | 关系 |
| --- | --- | --- |
| RBIC | 计算组织理论（Intent、Scope、Mandate、有界元计算） | 理论基线与形式性质；独立于具体实现 |
| mcbtodo | 工程实现与开放生态 | RBIC 的实践者；可在其他操作系统上实现 RBIC |
| CodeFlowOS | 底层资源机制研究（隔离、计量、可替换调度、底层权能） | 独立研究项目；为 RBIC 类系统提供底层机制，但 mcbtodo 不依赖它 |

定位判据（与外部材料概览及宪章一致）：

| 问题 | 回答 |
| --- | --- |
| 跨应用事件系统 | 是 |
| 声明式计算系统 | 是 |
| 计算图编译器 | 是 |
| 分布式计算运行时 | 是 |
| 资源感知规划器 | 是 |
| AI Agent 基础设施 | 是（可选能力，非前提） |
| 通用操作系统内核 | 否（CodeFlowOS 是独立项目） |
| 单纯的微服务编排平台 | 否 |
| 必须依赖大语言模型的系统 | 否 |

**Todo 是 mcbtodo 的重要原生应用，不是整个内核的定义。** 个人工作管理（Scope、项目资料、WorkItem、Calendar、Inbox、Focus）是生态中的一等应用，与计算运行时共享同一权能、资源与证据语义，但不拥有资源授予权。

## 2. 职责边界（五层）

| 层 | 核心作用 | 边界规则 |
| --- | --- | --- |
| Core | 定义计算的共同语言（RBIC 语义类型、契约） | 纯语义库；不拥有外部资源控制权；不维护全局可变状态 |
| Kernel | 实施最小可信计算规则（校验、接纳、许可、记账、恢复） | 可信状态机与执行门禁，不是整个 daemon；**准入规则**：若交给可替换第三方会破坏核心安全性或正确性，才进入 Kernel |
| Runtime | 装配、组织、监督并运行计算 | 可以替换组件（Planner、Executor、Store），但不能重新定义 Kernel 规则 |
| Platform | 对接操作系统与硬件机制 | 每项能力必须报告支持等级（Enforced／Accounted／BestEffort／Unsupported）；不得静默降级 |
| Ecosystem | 为用户提供独立、可组合的应用 | 应用不绕过 Kernel；不重复实现业务规则 |

**Core 与 Kernel 分离**：公共语义（类型、Schema、状态定义）不等于实际计算权威；强制校验只发生在 Kernel。

**TCB 边界**：Kernel 不是唯一可信基。操作系统、权威存储、可信契约注册与必要检查器同样影响保证；高级优化器与 Planner 不进入 TCB，其静态变换正确性由独立规则与证据保证。Kernel 不能证明任意源程序等价。

**当前仓库映射**（现状，不是要求一次性重命名；迁移动线遵循 [架构演进工作流](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/.agents/workflows/architecture-evolution.md)）：

| 现有组件 | 逻辑归属 |
| --- | --- |
| `crates/domain`、`crates/vault` | Work 领域与 Work Repository（用户可编辑主数据权威） |
| `crates/application` | Work 与 Flow 用例层 |
| `crates/ports`、`crates/protocol` | Core Contracts 与公共协议 |
| `crates/workflow` | Flow Compiler／Engine |
| `crates/execution`、`crates/plugin`、`crates/agent-codex` | Runtime Executor、Provider 接入与 Agent Provider |
| `crates/platform` | Platform 适配层 |
| `crates/storage-sqlite` | 各权威模块的持久化实现 |
| `crates/client`、`crates/tui`、独立仓库 [mcbtodo-desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) | SDK 与官方客户端 |
| `apps/mcbtodo`、`apps/mcbtodo-daemon`、`apps/mcbtodo-worker` | 统一入口、Runtime Host／Flow Coordinator、受控执行进程 |
| `xtask` | 符合性与工程工具 |

名称与程序见[命名规范](../naming.md)。命令入口统一为 `mcbtodo`。目标层名不自动产生新的 Cargo 包。

## 3. 权威分立

逻辑权力边界必须保持明确；单机环境允许多个可信角色位于同一 Runtime 进程，但**逻辑权威不得因同进程部署而合并**。

| 权威 | 拥有者 | 不得由谁取代 |
| --- | --- | --- |
| Environment Authority | Pack（软件包与环境管理） | Flow、Agent |
| Identity Authority | 可信身份管理机制 | 普通插件 |
| Delegation Authority | Mandate 签发与验证机制 | Planner |
| Scope Management | 对应 Scope 管理者 | 任意执行者 |
| Resource Authority | 实际资源域控制者 | 全局 Planner |
| Execution Authority | 对应计算协调权威 | Worker |
| OS Enforcement | Platform Backend 与底层系统 | AI |
| Flow State Authority | Flow Engine | Runtime Supervisor |
| Work State Authority | Work Engine | Flow、Agent |
| Evidence Validation | 对应验收权威 | 产物提供者单方面声明 |

规则：

1. 无论计划由人工、确定性算法还是 AI 生成，都必须经过相同的权能与资源校验（[RBIC-1000](../standards/rbic-1000-computational-model.md) I3、[RBIC-2200](../standards/rbic-2200-mandate.md) M4）。
2. Planner、Provider 与 Agent 不是 Mandate、Resource Grant 或 Execution Permit 的签发者或校验者。
3. 三个对象分离：Mandate（有权组织计算）／Resource Grant（已授予额度）／Execution Permit（允许 Attempt 开始）；分别由 Delegation、Resource、Execution 权威检查签发。
4. 验收与提供分离：任产业者不能单方面声明满足验收；Evidence 由对应验收权威校验（RBIC-5000）。
5. Scope 管理是组织职责，不授予权限，也不构成资源预留（RBIC-2000）。

## 4. 非目标

1. 不实现通用操作系统内核；底层机制属于 CodeFlowOS 独立研究。
2. 不实现通用编程语言或全特性 DSL；首版以结构化配置与 Builder 为参考前端。
3. 不追求透明跨 GPU／跨设备内存或跨设备全局强一致数据。
4. 不自动推断所有应用的业务语义；无适配器的应用明确 Unsupported。
5. 不承诺任意操作的 exactly-once；未知结果保留 OutcomeUnknown。
6. 不在所有平台同步首发；平台能力按支持等级独立声明，Windows／macOS 独立验收。
7. 不证明所有外部程序的正确性；外部效果只在明确接收方假设下建模。
8. 输入程序和模型输出不能赋予自身权限。通用 AI 作为输入工具时产生候选与建议。独立行动的 Agent 以 User 身份按已授予的权限提交、执行或验收。需要独立验收时，执行与验收主体由契约分开约束。见[主体与范围](../mcbtodo-design-principles.md)。
9. 首版不冻结 DSL、公共插件市场与多节点共识；不以迁移旧代码为开发主线。
10. 不要求普通用户学习 RBIC；理论机制只在需要高级控制时暴露。

外部材料的"研究不等于工业承诺"同样适用：路线图中的研究项不代表已交付能力。

## 5. 产品原则与使用环境

1. **机制最小化**：简单计算直接完成；不为简单路径引入意图图、AI 规划、远程设备查询或复杂计划（RBIC-0000 P09）。
2. **本地快速路径**：本地预绑定工作不访问 Coordinator、不触发 LLM、不做网络编码；简单操作仍保留必要的持久化与授权开销。
3. **失败显式**：不确定结果保留 Unknown；能力缺失显式报告；未知配置拒绝而非猜测。
4. **使用环境是装配方式**：Personal／Automation／Compute／Research 等 Profile 是同一生态的不同装配，不是不兼容的产品版本；普通用户无需理解 RBIC。
5. **可解释**：计划展示绑定理由、约束、拒绝原因与优化成本；敏感内容脱敏。

## 6. 演进纪律

1. **RFC 门槛**：改变语义、授权、存储权威、协议、持久化或外部效果保证必须经过 RFC；普通局部重构不需要。Accepted 仅代表设计确认；Verified 必须有测试或证明证据。
2. **历史保留**：编号递增，不覆盖已发布决策；已发生的外部效果不得被重新解释成未发生。
3. **删除优先**：删除抽象优先于叠加抽象；每个新核心概念必须说明不能由现有语义构造的理由。
4. **Agent 只提议**：编码 Agent 可以提出变更，但不能以自行编辑文档代替项目所有者批准。
5. **单一当前契约**。最新 stable Rust 上同步更新实现、消费者和测试。允许打破旧约定。协议、包、定义修订和执行身份各自核对。必要时一次性离线转换用户数据，不保留并行解释器。参见[术语](rbic-0001-terminology.md)。
6. **用户数据保全**：升级前备份持久化用户数据；快速开发不取消基本数据保全要求。
7. **标准登记**：RBIC／MAS 编号与状态生命周期由[标准索引](../standards/README.md)维护；理论定义、工程契约与平台机制分别维护，不互相替代。

## 7. 宪章级不变量

候选、长期约束；具体证明与测试归属见括号内标准。

| 编号 | 不变量 | 展开 |
| --- | --- | --- |
| C1 | Kernel 门禁：任何计算计划都经相同权能与资源校验，Provider／Planner／Agent 不能绕过 | RBIC-1000 I3、RBIC-2200 M4 |
| C2 | 权威分立：逻辑权威边界明确，不因同进程部署而合并 | RBIC-0001 §3.5、§3 |
| C3 | 每个 Vault 以根 Scope 统一确认业务变化。Markdown 承载可读内容，已接受修订和工作副本分开管理 | [格式与 Scope](../vault-standard.md) |
| C4 | 验收凭证据：完成判定以 Evidence 对照验收契约，不以退出码或自报 | RBIC-5000 V6、RBIC-1100 IN3 |
| C5 | 未知显式：不确定结果保留 OutcomeUnknown，不盲重试、不伪造成功 | RBIC-1000 I6、RBIC-4000 E4 |
| C6 | 机制最小化：简单计算不承担不必要机制；平台支持等级如实报告 | RBIC-0000 P09、RBIC-2200 §4.4 |

## 8. 与其他文档及标准的关系

- [设计文档](../design.md)：产品目标与约束（目标，不等于实现）。
- [架构说明](../architecture.md)：当前组件边界与运行时路径。
- [架构验收评估](../architecture-assessment.md)：带日期的验证证据。
- [标准索引](../standards/README.md)：RBIC 理论标准与 MAS 工程标准登记。
- [命名规范](../naming.md)、[许可与第三方材料](../licensing.md)、[贡献指南](../../CONTRIBUTING.md)。

MAS 系列：MAS-1000 Core & Kernel、MAS-2000 Runtime、MAS-3000 Protocol & SDK、MAS-4000 Fabric／Channel／Sync、MAS-5000 Pack、MAS-6000 Authority & Security、MAS-7000 Data & Storage 已为 Draft；MAS-8000 Ecosystem & UX、MAS-9000 Governance 仍为 Planned。

## 9. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | 权威边界何时需要独立进程／服务，何时保持同进程模块 | MAS-1000／MAS-2000 |
| 2 | Kernel TCB 的最小集合与检查器边界 | MAS-1000 |
| 3 | 生态内部耦合度与独立发布边界 | MAS-5000／MAS-9000 |
| 4 | CodeFlowOS 接口映射与平台能力对齐 | MAS-2000／CodeFlowOS 规范 |
| 5 | 公共插件市场与 DSL 的启用门槛 | MAS-5000／研究项 |
| 6 | 目标 crate 命名的包名／商标查验 | MAS-9000／[命名规范](../naming.md) |

## 10. 对齐记录

**来源**：2026-12-07，与 Gen IV 设计文档（第五、七、九、十一章：计算微内核架构、分布式组织、命名与标准体系、路线）及外部 Greenfield 规范 `00-foundation/01-charter.md`、`04-architecture/01-system.md`、`10-governance/02-rfc-process.md`、`10-governance/01-decisions.md` 对齐（外部材料无规范效力）。产品与现状文档的所有权不变：本宪章不复制 `design.md` 与 `architecture.md` 的具体内容。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| 定位（用户态系统软件／计算中间件）与三系统关系 | 采纳 | §1 |
| 是／否定位判据表 | 采纳 | §1 |
| Core／Kernel／Runtime／Platform／Ecosystem 分层与 Kernel 准入规则 | 采纳 | §2 |
| Kernel 是可信状态机而非整个 daemon；TCB 含存储事务与平台限制 | 采纳 | §2 |
| 权威分立表（环境、身份、委托、Scope、资源、执行、OS 强制、Flow／Work 状态、证据） | 采纳 | §3 |
| 单 Execution owner、各 Host 独立 allocator、无自动 failover | 采纳为分布式边界；细节归 RBIC-4200 | §3、§9 |
| 非目标清单与研究不等于工业承诺 | 采纳 | §4 |
| RFC 门槛、Accepted≠Verified、删除优先、Agent 只提议、历史保留 | 采纳 | §6 |
| 目标 workspace 结构与依赖方向 | 作为演进方向；现状以 §2 映射表与架构演进工作流为准 | §2、§9 |
| 目标 crate 命名 | 候选，需包名／商标查验；现行命名以 `naming.md` 为准 | §2、§9 |
| 外部十条原则 | 已在 RBIC-0000 §9 映射；本宪章只采纳定位与非目标 | RBIC-0000 §9 |
| D-101–110／O-01–12 决策与开放问题 | 与本文不冲突项不重复登记；冲突项以待决事项保留 | 各归属标准 |
