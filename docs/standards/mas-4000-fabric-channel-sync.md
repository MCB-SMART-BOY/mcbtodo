# MAS-4000 · Fabric／Channel／Sync 标准（跨域通信、交互与同步）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：MAS — mcbtodo Architecture Standards  
> 本文展开 [MAS-2000](mas-2000-runtime.md) §2 的 Fabric／Channel 与跨设备数据交换：部署拓扑与信任、Fabric 传输与 RPC、Channel 传输实现、Sync 数据权威与合并。语义归 [RBIC-4100](rbic-4100-channel.md)／[RBIC-4200](rbic-4200-distribution.md) 与[存储与同步模型](../storage-and-sync.md)；本文定义工程实现边界。对齐记录见 §11。

## 1. 职责与范围

**职责**：定义跨域通信与同步的工程契约——Host 身份与配对、Fabric 消息与 RPC 生命周期、Channel 传输实现类别、跨设备数据交换与冲突处理、Vault 发布协议在线格式。

**边界**：

- 分布式语义（权威局部性、未知结果、分区安全）归 RBIC-4200；Channel 语义（有界、顺序、取消、gap）归 RBIC-4100；Artifact 语义归 RBIC-5000。
- 数据权威、事务与恢复、备份规则归[存储与同步模型](../storage-and-sync.md)；存储 schema 与迁移归 MAS-7000（Draft）。
- 传输适配器与平台机制归 MAS-2000 §7；协议版本与错误模型归 MAS-3000。
- 密钥托管与信任分区工程归 MAS-6000（Draft）。

**非目标**：不实现自动 owner failover 或共识（研究项）；不承诺全局强一致任意数据；首版不做公共联邦与多租户跨组织协作。

## 2. 部署拓扑与信任

| 拓扑 | 形态 | 首版 |
| --- | --- | --- |
| Standalone | 同一 Runtime 本地调用 | 是 |
| Local Composite | 同设备多个 Scope 共享资源权威 | 是 |
| Distributed | 多设备 Scope 组合；固定协调者 | 是 |
| Hub | 常在线中心设备承担全局协调 | 后续 |
| Federated | 不同管理主体在显式授权下协作 | 后续 |

规则：

1. 拓扑是部署形态，不是不同计算模型；中心化／去中心化不是根本架构选择（RBIC-0004 §3? 见 RBIC-4200 §2）。
2. **HostId 绑定认证身份**（密钥或证书），不由显示名或地址决定；配对显式确认指纹／证书。
3. **发现不等于信任**：同网段、握手成功或显示名都不产生信任或授权。
4. 撤销后拒绝新调用；已发出的效果按能力取消（RBIC-4200 D2）。
5. 信任分区与密钥轮换属于本标准的开放问题，工程细节归 MAS-6000。

## 3. Fabric：传输、消息与 RPC

### 3.1 传输与消息封套

1. 传输候选：mTLS ＋ RPC／流式方案，先 spike 验证身份、版本、背压与取消；不先引入复杂共识。
2. 消息封套至少包含：协议版本、request_id、主体、期限（deadline）、nonce、correlation_id。
3. 防重放：nonce／序号与期限联合校验；旧消息拒绝并留痕。
4. 帧有大小上限；超限在写入前拒绝。

### 3.2 RPC 生命周期

Handshake／version／features → 认证请求 → admission／授权（**远端重新验证**）→ durable inbox → invoke／observe → receipt／status → ack／reconcile。

规则：

1. transport unavailable 与 remote outcome unknown 严格区分；超时不等于未发生（RBIC-4200 D3）。
2. 跨 Host 预留采用"按 authority 的临时预留 ＋ owner 协调提交／释放"；**不声称跨资源原子事务**。
3. 部分失败：释放已确认未执行的预留；未知使用保持隔离。
4. 分区期间本地已授权工作继续；无法访问远端权威时禁止新远程效果。
5. 目录快照只是可过期建议输入；容量以本地 allocator 与 Ledger 为准；资源描述的 `observed_at`／`valid_until` 过期即 Unavailable。

### 3.3 Channel 传输实现

1. 首版单 producer／单 consumer 有序序列；双向交互使用两个有向 Channel（避免双方等待死锁）。
2. 默认有界 credit／backpressure，禁止无限发送；容量以 items／bytes 显式声明。
3. close（正常结束）与 error／abort 区分；取消传播到双方；断线按契约 resume 或失败，不伪造连续流。
4. 持久模式记录序号、ack 与有限 replay window；接收方幂等消费；超期 gap 显式。临时模式断线丢失必须报告。
5. 背压不得静默改变事实事件（RBIC-5000 V3）。

## 4. Sync：数据权威与交换

### 4.1 数据权威

| 数据 | 权威 | 同步方式 |
| --- | --- | --- |
| 工作、日历、收录与关系 | [根 Scope 的提交](../vault-standard.md) | 授权范围内的连续变化或一致基线 |
| 文档与附件 | 已接纳内容修订，草稿由工作副本持有 | 传输获准的修订与精确字节，草稿单列 |
| Scope／Flow 定义、配置 | 声明式文件 + 已发布 Revision | Revision DAG 交换 |
| 编译 IR | 可重建缓存 | 不同步 |
| Execution／Attempt／outbox／inbox | 本地事务 DB（owner 权威） | 可复制只读摘要；owner 保持提交权 |
| Event Journal | 持久日志／DB | 游标、重放、保留策略 |
| Ledger | 事务 DB | 不同步（计量与结算本地权威） |
| Artifact | 独立内容存储 | 摘要与访问权；内容按策略复制 |
| 密钥／凭据 | OS credential store | 不同步 |

### 4.2 交换协议

独立根各自维护世代与游标。挂载允许导航，写入回到负责对象的根。离线编辑先形成提案。共同裁决前禁止跨根实时硬前置。移交应先让旧写入方持久封写，再允许唯一目标按同一交接凭据启用。多机执行可共用一个根。

1. **不同步正在运行的 SQLite 文件**；使用逻辑导出／幂等导入。
2. 事件身份纪律沿用仓库既有规则：`event_id`、`origin_device_id`、`event_type`、`entity_id`、payload、`created_at`、`observed_revision`、`idempotency_key`；本机 sequence 只作游标；时间戳不能独立决定事件身份、排序或冲突胜者。
3. 基于共同祖先做三方合并；语义 ID 冲突与删除／修改冲突保留两版本，需用户确认；**不以墙钟 last-write-wins 默默覆盖**。
4. 删除采用 tombstone／明确保留策略，不能误复活。
5. 定义 Revision 以不可变 manifest 与内容摘要表达；缺失内容拒绝执行并报告损坏。
6. 离线可编辑与运行已授权本地定义；撤销传播取决于授权期限与网络，严格即时撤销要求在线权威。

### 4.3 Vault 发布协议（候选）

1. 读取完整文件内容并解析验证，计算不可变 revision manifest（含引用的内容摘要）。
2. 先持久化内容对象与 manifest（临时文件、原子 rename、按平台必要 fsync），再由 SQLite 事务登记并 compare-and-set 发布指针。
3. 新执行引用已发布的不可变内容，而不是可变路径；断电语义需平台测试，不假设跨 DB 与 FS 原子。
4. 崩溃后未引用内容可清理；指针引用缺失文件时禁止执行并报告损坏。
5. 外部编辑检测只触发重新验证，不能覆盖旧执行的定义。

## 5. 版本、安全与时钟

1. 协议与定义 Revision 版本独立；运行中执行固定其版本（MAS-3000 §6）。
2. 加密传输不等于允许外发：数据跨局部性／Host 边界须显式 `data_egress` 授权与目的地 allowlist（RBIC-2200 §2）。
3. 不盲信对端 payload；远端重新验证权限、租约与资源。
4. 跨 Host 时钟可能偏移：因果与排序依赖逻辑序号与 correlation，不依赖墙钟；时钟偏移处理归 MAS-7000 开放问题。

## 6. 不变量

候选、未证明；证明义务属 [RBIC-9000](rbic-9000-formal-properties.md)；符合性证据归 MAS-9000（Planned）。

| 编号 | 不变量 | 展开 |
| --- | --- | --- |
| F1 | 身份绑定：HostId 与认证身份绑定，配对显式；发现不产生信任 | RBIC-4200 D2、D5 |
| F2 | 未知结果安全：transport unavailable 与 remote outcome unknown 分离；不盲重试 | RBIC-4200 D3 |
| F3 | 权威局部性：远端权威接受资源；不声称跨资源原子事务；无自动 failover | RBIC-4200 D1、D4 |
| F4 | 同步不覆盖：三方合并、冲突保留、tombstone 不复活；无墙钟 LWW | 存储与同步模型、RBIC-5000 |
| F5 | 有界传输：帧、credit、队列、replay window 均有上限；gap 显式 | RBIC-4100 C1、C5 |
| F6 | 发布原子性边界：内容先持久化、指针 CAS；不声称跨 DB／FS 原子 | 存储与同步模型 |

## 7. 失败语义

| 情形 | 处理 |
| --- | --- |
| 未配对或证书失效 | 拒绝连接／调用 |
| 消息重放或 nonce 复用 | 拒绝并留痕 |
| 传输失败 vs 响应丢失 | 分别映射 Unavailable 与 OutcomeUnknown |
| 远端部分失败 | 释放已确认未执行预留；未知隔离 |
| 分区 | 本地继续；禁止新远程效果；不转移 owner |
| 同步分区与冲突 | 保留两版本，用户确认；不静默覆盖 |
| 发布期间崩溃 | 恢复或报告损坏；旧执行版本固定 |
| 内容缺失 | 拒绝执行并报告损坏 |
| 超窗 gap／慢消费者 | 显式报告；不阻塞无关订阅 |
| 帧超限 | 写入前拒绝 |

## 8. 验收标准

1. 配对与认证：伪造身份、未配对、过期证书拒绝。
2. 防重放：重复 nonce／旧消息拒绝。
3. 远端复检：权限／资源不足在远端被拒绝，不信任 Coordinator 预测。
4. 交付：断网、丢响应、重复 RPC、分区场景符合 §7（T-12）。
5. Channel：背压、取消、close vs error、超窗 gap、断线恢复（T-13）。
6. 同步：三方合并、冲突保留、tombstone、离线编辑、撤销传播边界（T-15）。
7. 发布：并发编辑、发布中断、缺失内容、旧执行版本固定（T-14）。
8. Fabric 与 Sync 的导出／导入符合性套件可供其他实现运行。

## 9. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | mTLS 细节、密钥轮换与信任分区 | MAS-6000（Draft）／MAS-4000 修订 |
| 2 | 自动 owner failover 与共识 | RBIC-4200 研究项 |
| 3 | 三方合并算法细节与冲突界面 | MAS-8000（Planned）／MAS-7000 |
| 4 | Hub／Federated 的启用门槛 | RBIC-4200／MAS-9000 |
| 5 | 远程计量与配额 | MAS-6000（Draft） |
| 6 | Fabric 线格式与 Channel 数值参数（replay window 等） | MAS-3000／RBIC-4100 |

## 10. 相关规范

- [MAS-0000](mas-0000-charter.md)、[MAS-1000](mas-1000-core-kernel.md)、[MAS-2000](mas-2000-runtime.md)、[MAS-3000](mas-3000-protocol-sdk.md)、[标准索引](README.md)。
- RBIC：[2200](rbic-2200-mandate.md)、[4000](rbic-4000-execution.md)、[4100](rbic-4100-channel.md)、[4200](rbic-4200-distribution.md)、[5000](rbic-5000-observation.md)、[9000](rbic-9000-formal-properties.md)。
- 现有文档：[存储与同步模型](../storage-and-sync.md)、[架构说明](../architecture.md)、[系统部署](../../deploy/systemd/README.md)。

## 11. 对齐记录

**来源**：2026-12-07，与 Gen IV 设计文档 §7、§24、§33–34、§39（分布式组织、部署拓扑、Fabric、数据目录）及外部 Greenfield 规范 `06-distributed/01-fabric.md`、`06-distributed/02-channel-artifact.md`、`07-storage-security/01-storage-sync.md`、`04-architecture/01-system.md` 对齐（外部材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| 拓扑清单（Standalone／Local Composite／Peer／Hub／Federated） | 采纳为部署形态；首版仅前三者，Hub／Federated 后续 | §2 |
| HostId 绑定认证身份、显式配对、发现≠信任、撤销 | 采纳 | §2 |
| Fabric 消息封套、防重放、RPC 七阶段、远端复检 | 采纳 | §3 |
| transport unavailable vs remote outcome unknown | 采纳 | §3、§7 |
| 临时预留＋owner 协调；不声称跨资源原子事务 | 采纳 | §3 |
| 目录快照≠容量账本；observed_at／valid_until | 采纳 | §3 |
| Channel 单生产／单消费、双向两通道、有界 credit、close／error | 采纳 | §3.3 |
| 同步数据权威表、不同步运行中 SQLite、三方合并、拒绝 LWW、tombstone | 采纳；以现有 storage-and-sync.md 为权威细化 | §4 |
| 事件身份字段与"时间戳不能决定身份／排序／胜者" | 采纳（沿用仓库既有纪律） | §4.2 |
| Vault 发布协议（内容先持久化、指针 CAS、不假设跨库原子） | 采纳为候选协议 | §4.3 |
| 执行历史只读摘要、owner 保持提交权 | 采纳 | §4.1 |
| 自动 failover／共识 | 延期（研究项） | §9 #2 |
| 配置与 Pack、存储 schema、合并 UI | 不在本文展开 | MAS-5000（Draft）／MAS-7000（Draft）／MAS-8000（Planned） |
