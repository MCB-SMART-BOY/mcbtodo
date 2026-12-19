# MAS-2000 · Runtime 标准（运行时、资源管理及执行基础设施）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：MAS — mcbtodo Architecture Standards  
> 本文展开宪章 [MAS-0000](mas-0000-charter.md) §2 的 Runtime 层：组件职责与可替换性、进程与监督边界、调度与执行、观测/存储、恢复、平台适配。语义归 RBIC 标准；可信规则归 [MAS-1000](mas-1000-core-kernel.md)；本文定义运行时的装配、组织与运行边界。对齐记录见 §13。

## 1. 职责与范围

**Runtime 将 Core 定义的计算对象与 Kernel 实施的规则转化为实际运行行为。** 其职责是组织计算，而不是重新定义计算。

**边界**：

- 可信规则（权限、委托、接纳、许可、记账、恢复检查）属 Kernel，Runtime 只调用不得替代（MAS-1000）。
- 策略（规划、调度、缓存、路由、存储实现）可替换；替换不得改变语义与安全边界。
- 语义行为归 RBIC；平台机制与支持矩阵按 §7 声明。
- Flow 的编译、版本与运行状态由 Flow 组件负责；Runtime 提供执行与资源组织，不拥有 Flow 状态权威（MAS-0000 §3）。

**非目标**：不定义调度最优性；不实现 AI 规划；不定义协议线格式（MAS-3000）；不定义存储 schema（MAS-7000）；不承诺跨平台同等强制能力。

## 2. 组件与可替换性

| 组件 | 主要功能 | 可替换性 | 不得下放给替代者的规则 |
| --- | --- | --- | --- |
| Scope Manager | 创建、组合与管理计算域 | 管理机制可扩展 | Scope 成员解析与结构合法性（RBIC-2000） |
| Resource Controller | 管理资源权威与平台后端 | Backend 可替换 | 接纳与不超发规则（MAS-1000 admission） |
| Planner | 生成候选计算方案 | 高度可替换（含第三方／AI） | 输出必须经 Kernel 校验；不得自行授权或预留（RBIC-3000） |
| Executor | 接纳并实际运行操作 | Backend 可替换 | 不得绕过 Execution Permit 与 dispatch 复检 |
| Ledger | 记录资源授予与消耗 | 持久化实现可替换 | 账本合法性、结算键与幂等规则 |
| Registry | Operation 与 Provider 注册及发现 | 来源可扩展 | 能力声明只是请求，不构成授权（RBIC-1200） |
| Fabric | 跨主机、跨域通信 | Transport 可替换 | 认证、防重放与远端复检语义（RBIC-4200） |
| Channel | 建立受控交互通道 | 实现可替换 | 有界、顺序、取消与 gap 语义（RBIC-4100） |
| Store | 计算产物管理 | Storage 可替换 | 内容身份、访问策略与 GC 规则（RBIC-5000） |
| Trace | 收集执行轨迹 | 记录后端可替换 | 事件身份与完整性要求（RBIC-5000） |
| Supervisor | 生命周期与进程监督 | 平台适配 | 异常结果不得伪装为成功或未执行 |
| Router | 请求分派与能力绑定 | 策略可扩展 | 绑定结果不得绕过权能校验 |

**分离纪律**：Ledger 的存储实现可以替换，但账本合法性不能由第三方 Planner 决定；Executor 可以使用本地进程、容器或远程机制，但不能绕过 Execution Permit；Planner 可以完全由第三方实现（包括 AI），但其结果必须重新经过可信校验（MAS-0000 C1）。

## 3. 进程边界与部署形态

1. **默认模块化单体**：Compiler、Planner、Scheduler、Registry、Ledger、Store、Event Router 可共享 Rust 类型、事务接口与进程；仅在安全、故障、生命周期或远程边界需要时才序列化。
2. **不可信组件隔离**：Provider、Worker 与客户端隔离进程；远程 Runtime 是独立 Host。
3. **统一语义、非统一物理路径**：进程内调用与 Fabric 调用共享语义，不强制所有调用经过网络。
4. **单写者**：本地运行状态由 Runtime Host 单写入控制；Execution 在创建时固定 owner（RBIC-4200 D1）。
5. **无自动 owner failover（首版）**：owner 丢失时等待恢复或人工核对，避免 split brain；自动转移属 RBIC-4200 研究项。

**当前仓库映射**（现状；迁移遵循架构演进工作流）：

| 现有组件 | Runtime 职责 |
| --- | --- |
| `mcbtodo-daemon` | Runtime Host：执行拥有、协调、监督、持久化、协议服务 |
| `mcbtodo-worker` | 受控执行进程：接收显式派发，上报 receipt／失败／Unknown，不决定授权 |
| `crates/workflow` | Flow Compiler／Engine（组合语义与工作流状态权威） |
| `crates/storage-sqlite` | 本地事务持久化适配器 |
| `crates/client` | SDK：类型化调用，不直接访问 DB 或 Kernel 内部 |
| `crates/execution`、`crates/plugin` | Executor 后端与 Provider 接入 |

## 4. 调度与执行

1. **调度（首版）**：FIFO ＋ 稳定 tie-break；可选 priority 必须声明 starvation 策略；不引入 AI。并发与队列有显式上限。
2. **等待资源不得持有阻塞释放的数据库事务**；多资源请求按原子组合或稳定顺序处理并声明回退。
3. **执行器**：使用取消令牌、超时、进程组／作业对象等平台机制；取消不保证外部效果回滚。
4. **dispatch 复检**：发送前检查版本、权限、租约、取消；远端再次 admission（RBIC-2200 §5.4、RBIC-4000）。
5. **本地快速路径**：预绑定计划复用已验证版本并复检动态约束；不访问 Coordinator、不触发 LLM、不做网络编码；简单操作仍保留必要的持久化与授权开销。
6. **规划宿主**：默认内置低成本确定性策略；高级与第三方策略可安装，但用户选择 Planner 不授予其 Scope 管理权、资源授予权或任意网络访问。元预算与终止规则见 RBIC-3100。
7. **Registry**：注册包含契约版本、平台、能力与资源控制声明；升级／卸载不得删除运行中引用的契约与实现版本；能力变化触发绑定缓存失效。

## 5. 观测、Trace 与 Store

1. **观测管理**：订阅共享键含来源、schema、时效、投递、信任分区与 Provider 版本；每逻辑消费者独立授权、游标、过滤、激活去重与队列；慢消费者不阻塞无关订阅；撤销立即停发；来源离线标 stale／gap（RBIC-5000、RBIC-3200）。
2. **Trace**：事件／状态转移／绑定／诊断记录；日志不自动成为证据；审计写入失败对严格效果 fail-closed。
3. **Ledger**：append-only；结算键幂等；修正追加不覆盖；Capacity 与 Consumable 分离；超额记 incident（RBIC-2100、RBIC-5000）。
4. **Store**：Artifact 以内容身份与访问策略管理；引用不授予读取权限；GC 使用引用、保留期与活动 lease；跨权限去重不泄露存在性（RBIC-4100）。
5. **关闭流程**：停止接纳新激活；持久化游标与待派发；有界取消；未确认外部效果标 Unknown；释放已确认终止的预留；重启恢复。

## 6. 恢复与监督

1. **恢复表**（与 RBIC-4000 一致）：持久化 intent 前→安全恢复；intent 后发送前→按可重放协议／核对；远端接收未执行→以 durable inbox 证明后可重试；外部效果后 receipt 前→Unknown 核对；receipt durable 响应丢失→按 effect key 查询并幂等提交；owner 提交后释放前→按预留 id 结算；租约过期旧执行者→接收方 fencing 或隔离核对。
2. **不重放**：未知结果不自动重试；不伪造成功或未执行证据；预算按既有纪律保留。
3. **核对（Reconcile）**：查询外部事实、receipt、幂等查询或人工证据；记录证据来源、保证级别与时间；仍不确定则保留 Unknown。
4. **补偿**：作为新的显式 Operation，需要独立授权与 receipt，不是系统级通用回滚。

## 7. Platform 适配边界

| 接口 | 作用 |
| --- | --- |
| ProcessBackend | 创建、监督及终止执行进程 |
| ResourceBackend | 观察资源及实施限制 |
| AccountingBackend | 获取实际资源消耗 |
| IsolationBackend | 文件、网络、进程隔离 |
| TransportBackend | 本地 IPC 与平台通信 |
| CredentialBackend | 安全保存身份凭据 |
| PathsBackend | 平台原生路径解析 |
| ServiceBackend | 操作系统服务管理 |

规则：每项能力必须报告 Enforced／Accounted／BestEffort／Unsupported；严格预算与强制约束只建立在 Enforced 上，其余拒绝而非静默降级；Linux 首发，Windows／macOS 按适配器独立声明与验收；CodeFlowOS 作为未来后端研究。

## 8. 不变量

候选、未证明；证明义务属 [RBIC-9000](rbic-9000-formal-properties.md)；符合性证据归 MAS-9000（Planned）。

| 编号 | 不变量 | 展开 |
| --- | --- | --- |
| R1 | Runtime 不绕过 Kernel：所有执行路径经计划校验、资源接纳、许可与提交规则 | MAS-1000 K1、RBIC-1000 I3 |
| R2 | 单写者与单 owner：本地状态单写入；Execution owner 创建时固定 | RBIC-4200 D1、RBIC-4000 |
| R3 | 策略可替换、规则不可：替换 Planner／Executor／Store／Ledger 后端不改变语义与安全边界 | MAS-1000 §3.2、MAS-0000 C2 |
| R4 | 有界性：队列、并发、内存、规划预算均有上限；等待不持有阻塞事务 | RBIC-3100、RBIC-3000 |
| R5 | 恢复安全：未知结果保留、不盲重试、恢复幂等 | RBIC-1000 I6、RBIC-4000 E4–E5 |
| R6 | 平台诚实：支持等级如实报告，不静默降级 | RBIC-2200 §4.4、MAS-0000 C6 |

## 9. 失败语义

| 情形 | Runtime 处理 |
| --- | --- |
| Permit 过期／撤销 epoch 失效 | 拒绝 dispatch，留痕 |
| Worker 崩溃／超时 | 回收进程组；未确认效果标 Unknown，不重试 |
| Daemon 崩溃 | 重启按恢复表重建；未知结果保留，预算保留 |
| 远端不可用 | 本地已授权工作继续；禁止新远程效果；等待或失败明确 |
| 队列／并发溢出 | 按契约 block／reject／coalesce／drop_with_gap；事实事件不静默丢弃 |
| Planner 超预算 | 返回 best verified feasible 或 baseline；区分无解与未找到 |
| Provider 契约版本不匹配 | 拒绝注册／绑定；运行中执行保持其版本 |
| 平台不支持严格约束 | 拒绝，不降级 |

## 10. 验收标准

1. 执行路径门禁测试：对每个入口注入绕过尝试，必须被拒绝或不可达（K1）；Runtime 组件不可直接写成功状态。
2. 本地快速路径场景：媒体暂停→浏览器，零 AI／零远程 RPC／零网络编码，receipt 语义正确。
3. 有界性：并发与队列上限、取消、超时、进程组清理；压力下不无限增长。
4. 故障注入：在持久化 intent／发送／receipt／提交各边界崩溃，恢复行为符合 §6；未知结果不被重试。
5. 可替换性：替换 Planner／Store／Ledger 后端后，规则与不变量不变；符合性套件通过。
6. 平台矩阵：各平台能力与支持等级可检测、可诊断；严格约束在非 Enforced 平台被拒绝。

## 11. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | 进程边界阈值：何时从同进程模块拆为独立服务 | MAS-2000 修订 |
| 2 | Daemon 与 Worker 同步切换、契约不符时拒绝接入及在途执行处置 | MAS-3000（Draft） |
| 3 | 多 Runtime 实例的一致性与协调边界 | RBIC-4200／MAS-2000 |
| 4 | 调度 priority 与 starvation 策略 | MAS-2000 修订 |
| 5 | 存储适配器能力声明（事务、原子批、游标、快照、watch） | MAS-7000（Draft） |
| 6 | 平台后端实现矩阵与真实强制机制 | MAS-6000（Draft） |

## 12. 相关规范

- [MAS-0000](mas-0000-charter.md)、[MAS-1000](mas-1000-core-kernel.md)、[标准索引](README.md)。
- RBIC：[1000](rbic-1000-computational-model.md)、[1200](rbic-1200-operation.md)、[2100](rbic-2100-resource.md)、[2200](rbic-2200-mandate.md)、[3000](rbic-3000-plan.md)、[3100](rbic-3100-metacomputation.md)、[3200](rbic-3200-semantic-reuse.md)、[4000](rbic-4000-execution.md)、[4100](rbic-4100-channel.md)、[4200](rbic-4200-distribution.md)、[5000](rbic-5000-observation.md)。
- 现有文档：[架构说明](../architecture.md)、[存储与同步模型](../storage-and-sync.md)、[系统部署](../../deploy/systemd/README.md)。

## 13. 对齐记录

**来源**：2026-12-07，与 Gen IV 设计文档 §21–26（Runtime 组件、可替换性、Planner 策略生态、Platform 后端）及外部 Greenfield 规范 `04-architecture/01-system.md`、`04-architecture/02-rust-workspace.md`、`05-runtime/02-scheduling-observation.md`、`05-runtime/03-recovery.md`、`10-governance/01-decisions.md` 对齐（外部材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| 12 组件与"可替换策略／可信机制"分离 | 采纳 | §2 |
| 模块化单体默认；不可信 Provider／Worker 隔离；仅在必要边界序列化 | 采纳 | §3 |
| 进程内与 Fabric 调用统一语义、非统一物理路径 | 采纳 | §3 |
| 单 Execution owner、本地单写者、首版无自动 failover | 采纳 | §3、§6 |
| FIFO＋稳定 tie-break；priority 需 starvation 策略；不引入 AI 调度 | 采纳 | §4 |
| 等待资源不持有阻塞事务 | 采纳 | §4 |
| 本地快速路径（零 AI／远程 RPC／网络编码） | 采纳 | §4、§10 |
| Planner 策略生态（默认确定性、第三方可装、不增权限） | 采纳 | §4 |
| 观测订阅共享、慢消费者隔离、gap/stale | 采纳 | §5 |
| 关闭与恢复流程、Unknown 保留、不盲重试 | 采纳 | §5、§6 |
| Platform 八接口与支持等级 | 采纳 | §7 |
| 现有 daemon／worker 与 run store 机制 | 作为实现先例与迁移基线，不声称等价 Runtime 语义 | §3、§13 |
| 协议、存储 schema、配置与 Pack | 不在本文展开 | MAS-3000（Draft）／MAS-5000（Draft）／MAS-7000（Draft） |
