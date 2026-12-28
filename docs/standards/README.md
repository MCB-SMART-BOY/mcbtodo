# mcbtodo 理论与工程标准

**2026-12-19 对齐**。工作区层的[Vault 与 Scope 标准](../vault-standard.md)已获批准。登记表列出 16 份 RBIC 和 8 份 MAS 草案（Draft），另有两份 MAS 只登记了计划（Planned）。理解日常命令先查[当前实现](../architecture.md)。表设计、事务和一次性迁移取舍查[工程架构](../vault-architecture.md)。草案不为旧布局、协议或 CLI 建立长期支持线。当前产品覆盖和原型顺序见[统一蓝图](../blueprint-review.md)。分布式标准中的首版仅指协作原型。

本目录登记两套规范草案。

| 体系 | 全称与定位 | 职责 |
| --- | --- | --- |
| RBIC | Resource-Bounded Intent Computing，资源约束下的意图计算 | 计算思想、基本抽象与形式化语义（理论） |
| MAS | mcbtodo Architecture Standards | 软件实现、公共协议与生态契约（工程） |

CodeFlowOS Specifications 是第三套体系（底层资源机制），归该项目所有；本目录不定义其内容，只保留三者的映射关系：RBIC 规定合法计算的组织语义，MAS 规定 mcbtodo 的实现边界，CodeFlowOS 提供底层执行与控制机制。理论定义、工程实现与平台机制之间通过明确映射连接：MAS 不重新定义 Mandate 的数学含义，RBIC 也不规定 Socket 路径或配置文件格式。

## 编号与状态

- 编号一经批准（Accepted）即保持稳定，不因后续架构讨论重排；被取代的规范标记 Superseded，并保留编号与历史。
- 状态生命周期：`Draft`（起草）→ `Proposed`（评审中）→ `Accepted`（已批准）→ `Superseded`（已被取代）。
- 点开登记表中有正文的编号可以查阅草案（`Draft`），内容是设计基线与研究假设，不能据此判断某项功能已交付或某项性质已被证明。
- MAS-8000 与 MAS-9000 仅登记了方向（`Planned`），还没有可供评审的正文。核对当前版本时，先看[兼容表](../compatibility.md)和[可执行的工程检查](../engineering.md)。

## 规范必备内容

每份规范必须明确：职责、权威、不变量、接口、生命周期、失败语义、破坏性变化的切换与验收条件；并带有状态与日期头部，说明与其他文档的关系。数学符号与形式化定义自 RBIC-1000 起引入。

## 登记表

### RBIC 理论标准

| 编号 | 标题 | 内容 | 状态 |
| --- | --- | --- | --- |
| [RBIC-0000](rbic-0000-foundations.md) | Foundations · 计算思想宣言 | 研究动机、九项原则与非目标 | Draft |
| [RBIC-0001](rbic-0001-terminology.md) | Terminology · 计算术语体系 | 冻结基本计算抽象的名称与语义边界 | Draft |
| [RBIC-1000](rbic-1000-computational-model.md) | Computational Model · 最小计算模型 | 状态、操作语义及不变量 | Draft |
| [RBIC-1100](rbic-1100-intent.md) | Intent | 意图结构、表达层次与澄清 | Draft |
| [RBIC-1200](rbic-1200-operation.md) | Operation | 操作契约、效果与选择 | Draft |
| [RBIC-2000](rbic-2000-scope.md) | Scope | 计算域、组合关系与成员解析 | Draft |
| [RBIC-2100](rbic-2100-resource.md) | Resource | 资源描述、五类约束与计量 | Draft |
| [RBIC-2200](rbic-2200-mandate.md) | Mandate | 委托、授权与预算 | Draft |
| [RBIC-3000](rbic-3000-plan.md) | Plan | 计算组合、方案合法性与规划边界 | Draft |
| [RBIC-3100](rbic-3100-metacomputation.md) | Metacomputation | 有界元计算与 Trusted Base | Draft |
| [RBIC-3200](rbic-3200-semantic-reuse.md) | Semantic Reuse | 合法重写与共享观察 | Draft |
| [RBIC-4000](rbic-4000-execution.md) | Execution | 执行、提交与恢复 | Draft |
| [RBIC-4100](rbic-4100-channel.md) | Channel | 交互、背压与 ArtifactRef | Draft |
| [RBIC-4200](rbic-4200-distribution.md) | Distribution | 部署拓扑、Fabric 与远程执行 | Draft |
| [RBIC-5000](rbic-5000-observation.md) | Observation | Event、State 与 Evidence/Ledger 记录 | Draft |
| [RBIC-9000](rbic-9000-formal-properties.md) | Formal Properties | 不变量目录、候选定理与验证方法 | Draft |

### MAS 工程标准

| 编号 | 标题 | 内容 | 状态 |
| --- | --- | --- | --- |
| [MAS-0000](mas-0000-charter.md) | Charter · 架构宪章 | 产品定位、权威分立、分层与演进纪律 | Draft |
| [MAS-1000](mas-1000-core-kernel.md) | Core & Kernel | 语义库边界、Kernel 权威模块与准入 | Draft |
| [MAS-2000](mas-2000-runtime.md) | Runtime | 运行时组件、可替换性、进程边界与平台适配 | Draft |
| [MAS-3000](mas-3000-protocol-sdk.md) | Protocol & SDK | 公共协议、SDK 表面、版本与幂等 | Draft |
| [MAS-4000](mas-4000-fabric-channel-sync.md) | Fabric / Channel / Sync | Fabric 传输、Channel 实现与跨设备同步 | Draft |
| [MAS-5000](mas-5000-pack.md) | Pack | 包模型、安装/激活/锁定、环境与 Doctor | Draft |
| [MAS-6000](mas-6000-authority-security.md) | Authority & Security | 威胁模型、授权复检、隔离与供应链 | Draft |
| [MAS-7000](mas-7000-data-storage.md) | Data & Storage | 数据权威、持久化事务、迁移与保留 | Draft |
| MAS-8000 | Ecosystem & UX | 生态应用、客户端及用户体验 | Planned |
| MAS-9000 | Governance | 社区治理、兼容性与符合性测试 | Planned |

## 外部参考材料处置

外部 Greenfield 规范（`mcbtodo-spec-v0.1.0-draft/`）逐文件处置如下。该材料无规范效力；外部编号（FR／NFR／T／INV／D／O／RFC-000x）不进入本仓库编号体系，本登记表与 RBIC／MAS 编号为准。

| 外部文件 | 处置 | 落点 |
| --- | --- | --- |
| 00-foundation/01-charter.md | 原则与非目标映射；九原则保持规范性 | RBIC-0000 §9 |
| 00-foundation/02-glossary.md | 术语逐项裁决 | RBIC-0001 §6 |
| 01-requirements/01-functional.md | 需求基线映射到产品与路线；不另立需求编号体系 | design.md、architecture.md、研究路线 |
| 01-requirements/02-quality.md | 质量属性与测量要求 | 架构验收评估、研究实验 |
| 01-requirements/03-product.md | 产品形态 | design.md、architecture.md |
| 02-semantics/00-model.md | 语义环境与 INV 映射 | RBIC-1000 §5.1、RBIC-2000、RBIC-1100 |
| 02-semantics/01-scope.md | 集合代数与快照解析 | RBIC-2000 |
| 02-semantics/02-computation.md | 计算代数与 selector | RBIC-3000、RBIC-1200 |
| 02-semantics/03-operation-effects.md | 契约、效果、重试、错误 | RBIC-1200 |
| 02-semantics/04-events-time.md | 事件、状态、投递与反馈 | RBIC-5000 |
| 02-semantics/05-resource-mandate.md | 资源与委托 | RBIC-2200、RBIC-2100 |
| 03-compiler/01-ir.md | 管线、Plan 记录、重规划 | RBIC-3000 |
| 03-compiler/02-optimization.md | 重写规则与共享观察 | RBIC-3200 |
| 03-compiler/03-planning.md | 规划可信基线、元预算 | RBIC-3000 §5、RBIC-3100 |
| 04-architecture/01-system.md | 进程边界与权威划分（工程） | 架构说明；MAS-1000（Draft）、MAS-2000（Draft） |
| 04-architecture/02-rust-workspace.md | workspace 结构与依赖候选 | MAS-0000（Draft）／MAS-3000（Draft）；naming.md |
| 04-architecture/03-interfaces.md | 接口契约草案 | MAS-3000（Draft） |
| 05-runtime/01-kernel-execution.md | 状态机与提交协议 | RBIC-4000 |
| 05-runtime/02-scheduling-observation.md | 调度与观察快速路径 | RBIC-4000、RBIC-5000；MAS-2000（Draft） |
| 05-runtime/03-recovery.md | 故障恢复与 fencing | RBIC-4000 |
| 06-distributed/01-fabric.md | 拓扑、RPC、分区 | RBIC-4200；MAS-4000（Draft） |
| 06-distributed/02-channel-artifact.md | Channel 与 ArtifactRef | RBIC-4100；MAS-4000（Draft） |
| 07-storage-security/01-storage-sync.md | 数据权威、发布协议、同步 | storage-and-sync.md；MAS-4000（Draft）、MAS-7000（Draft） |
| 07-storage-security/02-security.md | 威胁模型与权限 | MAS-6000（Draft） |
| 07-storage-security/03-evidence-ledger.md | Evidence／Trace／Ledger 记录 | RBIC-5000；MAS-7000（Draft） |
| 08-ecosystem/01-provider-sdk.md | Provider 生命周期与 SDK | MAS-3000（Draft） |
| 08-ecosystem/02-config-pack-cli.md | 配置、CLI、Pack | MAS-5000（Draft）／MAS-8000（Planned） |
| 08-ecosystem/03-agent.md | AI 提议流程 | RBIC-1100、RBIC-1200、RBIC-3100；MAS-6000（Draft）、MAS-8000（Planned） |
| 09-delivery/01-roadmap.md | 阶段与门槛 | 研究路线、工程计划 |
| 09-delivery/02-testing.md | 测试矩阵与 T-01–24 | 各标准验收节；MAS-9000（Planned） |
| 09-delivery/03-traceability.md | 缺陷→需求→验收追踪 | 本表；MAS-9000（Planned） |
| 10-governance/01-decisions.md | D／O 决策登记 | 各标准开放问题；本登记状态生命周期 |
| 10-governance/02-rfc-process.md | RFC 状态机与模板 | 本登记状态生命周期；RFC 流程 |
| rfcs/0001-scope-and-computation.md | Scope／计算分离 | RBIC-2000、RBIC-3000 |
| rfcs/0002-contracts-and-rewrites.md | 契约与合法重写 | RBIC-1200、RBIC-3200 |
| rfcs/0003-authority-and-failure.md | 权威与故障 | RBIC-2200、RBIC-4000、RBIC-4200 |
| rfcs/0004-definition-revisions.md | 不可变定义 Revision | storage-and-sync.md；MAS-7000（Draft） |
| examples/README.md、media-pause.json | 参考用例 | 符合性 fixture 候选（MAS-9000） |
| examples/remote-inference.md | 跨设备推理用例 | RBIC-2200／3100／4200 示例 |
| examples/shared-observation.md | 共享观察用例 | RBIC-3200 示例 |
| schemas/README.md、flow-example.schema.json | 结构 fixture | 符合性 fixture 候选（MAS-9000） |
| research/01-program.md | 研究计划与基线 | 研究记录；RBIC-9000 输入 |
| VALIDATION.md、AGENTS.md、README.md（包内） | 包元数据与检查记录 | references/README.md |

**编号映射**：外部 FR-xx／NFR-xx／T-xx／INV-xx／D-xxx／O-xx／RFC-000x 均为包内编号，仅用于该材料内部追踪；本仓库标准编号（RBIC-xxxx／MAS-xxxx）与状态生命周期以本登记表为准。外部验收 ID（T-xx）在对应标准的验收节中只作为场景来源引用，不构成本仓库测试 ID。

## 与其他文档的关系

- [产品设计与技术架构规范](../design.md)：产品目标与约束，保持不变。
- [架构说明](../architecture.md)：当前实现的组件边界与运行时路径。
- [架构验收评估](../architecture-assessment.md)：带日期的验证证据。
- 本目录：前瞻性的计算组织模型与工程契约草案。规范在被批准前不改变上述文档的所有权，也不构成对现有行为的声明；规范与实现出现出入时，以实现及其测试为准，并修订相应规范草案。

## 语言

中文为主，英文术语在正式语境优先；代码、协议与命令行示例保持原文。
