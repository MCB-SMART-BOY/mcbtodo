# MAS-7000 · Data & Storage 标准（数据、存储及迁移）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：MAS — mcbtodo Architecture Standards  
> 本文展开宪章 [MAS-0000](mas-0000-charter.md) §2 与 [MAS-2000](mas-2000-runtime.md) §5 的存储层：数据权威、物理布局、持久化契约与事务、发布存储、备份恢复、迁移、保留与 GC、存储适配器能力声明。数据语义归 RBIC-5000（记录）与 RBIC-4000（执行状态）；同步交换归 [MAS-4000](mas-4000-fabric-channel-sync.md)；当前恢复与备份规则以[存储与同步模型](../storage-and-sync.md)为准。对齐记录见 §13。

## 1. 职责与范围

**职责**：定义数据与存储的工程边界——谁拥有哪类数据、文件放在哪里、事务与恢复规则、持久化适配器契约、schema 迁移、备份与保留。

**边界**：

- 数据语义（Event／Trace／Evidence／Ledger 记录）归 RBIC-5000；执行状态语义归 RBIC-4000；同步协议归 MAS-4000；安全与秘密归 MAS-6000；环境与包数据归 MAS-5000。
- 当前数据权威、事务与恢复规则、备份包含项由[存储与同步模型](../storage-and-sync.md)定义；本文补充工程契约，不另立一套规则。
- 现有实现：`crates/storage-sqlite`（Daemon 与 Vault 使用的持久化适配器，连接由适配器持有），现状见[架构说明](../architecture.md)。

**非目标**：不冻结 SQL schema；不支持网络共享 SQLite 文件；不承诺全局强一致；加密落盘属开放问题（见 §11）。

## 2. 数据权威

| 数据 | 权威 | 说明 |
| --- | --- | --- |
| 人类任务、笔记、日历定义 | Vault Markdown | 用户可编辑；稳定 ID |
| Scope／Flow 定义、配置 | 声明式文件 + 已发布 Revision | 未发布草稿不执行；发布后不可变 |
| 编译 IR | 可重建缓存 | 非权威，按内容／版本失效 |
| Execution／Attempt／outbox／inbox | 本地事务 DB（owner） | 单写入控制；条件提交 |
| Event Journal | 持久日志／DB | 游标、重放、保留策略 |
| Ledger | 事务 DB | 计量与结算；不强制 OS 限制 |
| Artifact | 独立内容存储 | 摘要、访问权、生命周期 |
| 密钥／凭据 | OS credential store | 不写 Markdown、日志或普通配置 |

规则：每类数据恰好一个权威；派生物可重建；权威变更需 RFC；任何组件不得默默覆盖用户定义。

## 3. 物理布局与生命周期

1. 按生命周期分类：配置（config）、持久数据（data）、状态（state）、缓存（cache）、运行时（sockets／locks／sessions）；不为每个组件创建隐藏目录。
2. 遵循平台原生目录约定（Linux XDG；Windows／macOS 对应约定）；路径由 Platform PathsBackend 解析（MAS-2000 §7），Pack 与 Runtime 不硬编码。
3. 当前实现基线：配置位于 `~/.config/mcbtodo/`，可变数据位于 `~/.mcbtodo/`（以 [README](../../README.md) 为准）；目标分类见设计基线 §39，迁移需显式工具与备份。
4. 文件权限按最小权限设置；单用户为默认边界；socket、锁与临时文件不参与逻辑同步。

## 4. 持久化契约与事务

1. **业务仓库按事务职责划分**（沿用现有架构演进纪律）：`FocusStore`、`TimerStore`、`WorkflowRunStore`、`CompletionEventStore`、`ProposalStore`、`AgentBudgetStore`、`NotificationStore` 等；核心不接受任意 SQL、连接、statement、row 或适配器事务对象。
2. **原子状态转换**：Attempt 的 Claim→Start→Commit 与预算预留在同一事务边界内提交；CAS 拒绝过期版本；旧 fence 拒绝权威提交（MAS-1000 K4、RBIC-4000 E2／E5）。
3. **幂等**：结算、回收与结果提交按幂等键；重复消息不改变账本或重复提交（RBIC-2100 R4、RBIC-5000 V7）。
4. **未知结果**：结果事务失败或响应丢失时保留 `outcome_unknown` 与已占用预算；不得伪造成功或未执行。
5. **outbox／inbox**：派发意图与事件写入同事务；游标可续读；重启后恢复而不重放未知效果。
6. **能力声明**：每个适配器说明 transactions、atomic batch、durable cursor、snapshot、concurrent read、watch 中的保证；所需能力缺失时明确诊断或拒绝启用该后端，不静默降级。
7. 存储引擎可替换（SQLite 为默认候选）；内存、Postgres 或远端实现仅在真实需求下引入。

## 5. 发布存储与内容对象

1. 已发布定义由不可变 revision manifest 与内容摘要表达；发布指针由事务 CAS 更新（MAS-4000 §4.3、[存储与同步模型](../storage-and-sync.md)）。
2. 内容对象先持久化（临时文件、原子 rename、按平台必要 fsync），再登记 manifest；不假设跨 DB 与文件系统原子。
3. 执行引用已发布的不可变内容，不引用可变路径；指针引用缺失内容时拒绝执行并报告损坏。
4. 崩溃后未引用内容可清理；清理不得删除仍被引用或运行中 lease 保护的对象。
5. 外部编辑检测只触发重新验证，不覆盖旧执行的定义。

## 6. 备份、恢复与保留

1. **备份**必须同时覆盖可引用内容与事务快照，并做恢复演练；只复制数据库文件而不覆盖内容对象视为不完整备份。
2. **恢复校验**：恢复后验证引用完整性、schema 版本与账本一致性；不匹配则报告，不进入静默降级。
3. **保留分类**：审计／状态必要 journal 与高频 telemetry 区分；Trace／Evidence／Ledger 的保留期可配置且有明确策略；默认不保存明文敏感输入（MAS-6000 §4）。
4. **Artifact GC**：使用引用、保留期限与活动 lease；不得删除正在使用的 Artifact；删除采用明确策略，不静默砍除被引用的对象。
5. **损坏处理**：检测到损坏时拒绝相关执行并报告；不猜测、不自动重建用户数据。

## 7. 迁移与兼容

1. `schema_version` 显式管理；迁移有日志、有备份、可回滚；不支持的旧版本显式拒绝，不静默转换。
2. 迁移只向前推进且需批准；破坏性变更必须提供导出／恢复路径；迁移测试与真实旧数据兼容性验证。
3. 快速演进不取消用户数据保全；升级前备份持久化数据（MAS-0000 §6）。
4. 运行中执行固定其定义与 schema 版本；已发生外部效果不被重新解释。

## 8. 不变量

候选、未证明；证明义务属 [RBIC-9000](rbic-9000-formal-properties.md)；符合性证据归 MAS-9000（Planned）。

| 编号 | 不变量 | 展开 |
| --- | --- | --- |
| D1 | 单一权威：每类数据恰好一个权威，派生物可重建，不静默覆盖 | 存储与同步模型、MAS-0000 C3 |
| D2 | 单写者与事务原子：claim／fence／commit 与预算同事务；CAS 拒绝过期版本 | RBIC-4000 E2／E5、MAS-1000 K4 |
| D3 | 不可变发布：revision manifest 与内容摘要不可改写；指针 CAS | RBIC-3000 P2、MAS-4000 F6 |
| D4 | 幂等与未知保留：重复消息不重复结算；未知结果保留并阻断自动重试 | RBIC-2100 R4、RBIC-5000 V7、RBIC-1000 I6 |
| D5 | 能力诚实：适配器能力显式声明；缺失时诊断或拒绝，不静默降级 | MAS-2000 R6 |
| D6 | 保留与可恢复：备份覆盖内容＋事务；引用对象不被 GC；损坏报告不猜测 | MAS-6000 S5 |

## 9. 失败语义

| 情形 | 处理 |
| --- | --- |
| 不支持的 schema_version | 显式拒绝；不静默转换 |
| 迁移失败 | 回滚到备份／上一 generation |
| 发布期间崩溃 | 恢复或报告损坏；旧执行版本固定 |
| 内容缺失或损坏 | 拒绝相关执行并报告 |
| 适配器能力缺失 | 诊断并拒绝启用，不降级 |
| 并发写冲突 | CAS 拒绝并返回当前版本 |
| 磁盘满 | 拒绝写入；严格效果 fail-closed |
| 恢复校验不匹配 | 报告；不进入静默降级 |
| GC 遇到被引用对象 | 跳过并保留 lease |

## 10. 验收标准

1. 事务：原子 claim／start／commit；stale fence 拒绝；预算同事务；回滚不产生部分状态。
2. 崩溃边界：发布、receipt、提交各点注入崩溃，恢复符合 §5／§6。
3. 能力矩阵：每个后端按 transactions／atomic batch／cursor／snapshot／concurrent read／watch 测试；缺失能力明确诊断。
4. 迁移：备份、向前迁移、拒绝不支持版本、旧数据兼容。
5. 备份／恢复演练：内容＋事务完整；引用完整性校验。
6. 保留与 GC：引用对象不被删除；保留期策略生效。
7. 损坏检测与报告；不猜测修复。

## 11. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | 静态加密与密钥管理 | MAS-6000（Draft）／MAS-7000 修订 |
| 2 | 多用户与共享存储边界 | MAS-7000 修订／RBIC-4200 |
| 3 | 非 SQLite 引擎（Postgres／远端）的引入门槛 | MAS-7000 修订 |
| 4 | Artifact 去重、GC 与保留期默认值 | MAS-7000 修订 |
| 5 | 迁移工具与真实旧数据回归套件 | MAS-7000 修订／MAS-9000 |
| 6 | 跨设备物理存储与逻辑同步的边界 | MAS-4000（Draft） |

## 12. 相关规范

- [MAS-0000](mas-0000-charter.md)、[MAS-1000](mas-1000-core-kernel.md)、[MAS-2000](mas-2000-runtime.md)、[MAS-4000](mas-4000-fabric-channel-sync.md)、[MAS-5000](mas-5000-pack.md)、[MAS-6000](mas-6000-authority-security.md)、[标准索引](README.md)。
- RBIC：[2100](rbic-2100-resource.md)、[3000](rbic-3000-plan.md)、[4000](rbic-4000-execution.md)、[5000](rbic-5000-observation.md)、[9000](rbic-9000-formal-properties.md)。
- 现有文档：[存储与同步模型](../storage-and-sync.md)、[架构说明](../architecture.md)、[README](../../README.md)。

## 13. 对齐记录

**来源**：2026-12-07，与 Gen IV 设计文档 §39、§48（物理目录、模块迁移）及外部 Greenfield 规范 `07-storage-security/01-storage-sync.md`、`07-storage-security/03-evidence-ledger.md`、`04-architecture/02-rust-workspace.md`（组合根与依赖方向）对齐；同时以现有[存储与同步模型](../storage-and-sync.md)与架构演进工作流的存储门禁为权威基线（外部材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| 数据权威表（Markdown、发布 Revision、IR 缓存、执行状态、事件日志、Ledger、Artifact、凭据） | 采纳；以 storage-and-sync.md 为权威细化 | §2 |
| 按生命周期分类的物理目录 | 采纳；路径由 PathsBackend 解析，当前路径以 README 为准 | §3 |
| 业务仓库按事务职责划分、核心不接受任意 SQL | 采纳（沿用现有架构演进纪律） | §4 |
| 原子 claim／fence／commit、预算同事务、幂等、未知保留 | 采纳 | §4 |
| 适配器能力声明（事务、原子批、游标、快照、并发读、watch） | 采纳 | §4 |
| Vault 发布协议（内容先持久化、指针 CAS、不假设跨库原子） | 采纳；细节以 storage-and-sync.md 与 MAS-4000 §4.3 为准 | §5 |
| 备份覆盖内容＋事务、恢复演练、保留分类、Artifact lease GC | 采纳 | §6 |
| 迁移显式、备份、schema_version 拒绝 | 采纳 | §7 |
| 不同步运行中 SQLite；同步协议归 MAS-4000 | 采纳 | §1、§11 #6 |
| 静态加密、多用户、非 SQLite 引擎 | 延期，归属见 §11 | §11 |
| 现有 `storage-sqlite` 机制 | 作为实现先例与兼容基线，不声称等价完整存储标准 | §1、§13 |
