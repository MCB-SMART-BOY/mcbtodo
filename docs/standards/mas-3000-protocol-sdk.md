# MAS-3000 · Protocol & SDK 标准（公共协议与 SDK）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：MAS — mcbtodo Architecture Standards  
> 本文展开宪章 [MAS-0000](mas-0000-charter.md) §2 的对外契约层与 [MAS-2000](mas-2000-runtime.md) 的对外接口：协议分层、身份与授权边界、SDK 表面、错误模型、版本兼容、传输适配与符合性。语义归 RBIC 标准；本文定义工程协议与 SDK 契约。对齐记录见 §13。

## 1. 职责与范围

**职责**：定义 mcbtodo 各进程与各语言之间的公共协议表面——客户端↔Runtime、Runtime↔Worker、Runtime↔远端、Provider 插件、Agent 适配器与 SDK 的类型化契约、版本规则、认证与幂等语义。

**边界**：

- 业务语义与状态机归 RBIC 标准；本协议只承载，不重新定义。
- 传输机制（Unix socket、命名管道、stdio、Fabric）可替换；协议语义不随传输改变（MAS-2000 §3）。
- 存储 schema 归 MAS-7000；界面布局归 MAS-8000；Agent 适配器的既有契约见[适配器协议](../agent-adapter.md)。
- Kernel 规则归 MAS-1000；本协议的任何字段都不能替代 Kernel 校验。

**非目标**：不冻结首版线格式的全部细节；不定义外部语言 SDK 的完整集合；不定义公共包市场的分发策略。

## 2. 协议分层

| 边界 | 传输（候选） | 内容 |
| --- | --- | --- |
| 客户端 ↔ Runtime | 本机 Unix socket／Windows 命名管道 | 查询、计划、启动、取消、订阅、核对 |
| Runtime ↔ Worker | 本机 socket／stdio（有界帧） | 派发、启动确认、receipt、取消、监督 |
| Runtime ↔ 远端 Runtime | Fabric（认证通道） | 远程接纳、执行、receipt、核对（RBIC-4200） |
| Provider 插件 | 有界 stdio JSON 帧 | 注册、调用、观察、取消 |
| Agent 适配器 | Unix socket／stdio（既有契约） | 会话、请求、通知、授权（见 agent-adapter.md） |
| SDK | Rust 类型化 DTO／外部语言协议 | 与上述边界共享同一语义 |

规则：

1. 统一语义、非统一物理路径：进程内调用不强制经过 loopback RPC，但必须共享同一校验与错误语义。
2. 每一跳都认证；帧有版本、大小上限与关联 ID；无无界队列。
3. 逻辑模块不等于进程或微服务；仅在安全、故障、生命周期或远程边界需要时序列化（MAS-2000 §3）。
4. SDK 使用公开 DTO，不直接访问数据库、Kernel 内部状态或进程内部类型；禁止循环 crate 依赖（MAS-1000 §2.2）。

## 3. 身份、主体与授权

1. **主体来自认证通道**：请求主体由 peer 凭据（Unix socket 对端身份）或认证密钥确定，不信任用户字段声称的身份；读查询同样授权。
2. **边界复检**：计划、启动、读取、敏感 Artifact 访问与外发在各自边界重新校验（RBIC-2200 §5.4）；Kernel 规则不可被协议字段绕过。
3. **不可构造的授权对象**：客户端不能自行构造有效 Grant、Reservation 或 Permit；它们只能由对应权威生成并绑定身份、期限与栅栏。
4. **配对与撤销**：配对只对该范围建立信任，不是一揽子授权；撤销后拒绝新调用，已发出的效果按能力取消（RBIC-4200）。
5. **最短会话**：请求超时不表示操作未发生；客户端断线不自动取消持久执行；显式取消与授权撤销触发各自策略。

## 4. SDK 表面

### 4.1 定义与执行 API（语义表面，命令名不冻结）

| 操作 | 输入 → 输出 |
| --- | --- |
| ValidateDefinition | 源定义 + 期望 Revision → 诊断（含 span） |
| PublishDefinition | 源定义 + 期望 Revision → 新 Revision／冲突 |
| Plan | 定义引用 + 参数 + Mandate → Plan + 解释 |
| Start | Plan 引用 + 客户端请求 ID → Execution |
| GetExecution | 执行 ID → 状态与证据引用 |
| Cancel | 执行 ID → 取消请求结果 |
| Watch | 过滤 + 游标 → 事件流 |
| Reconcile | 执行 ID + 证据 → 核对决定 |

规则：已发布定义 Revision 不可变；发布基于 compare-and-set 与期望 Revision；运行中执行固定其定义与契约版本；Start 的请求 ID 在（主体、接口、定义）作用域内幂等，同 key 不同输入拒绝。

### 4.2 Provider 契约

Manifest 至少包含：provider_id、包版本、协议版本、契约（ID／版本）、平台、申请的权限、资源控制声明、效果与重试声明、入口与摘要、信任级别。注册是请求，不是授权；能力变化触发绑定缓存失效；升级或卸载不得删除运行中引用的契约与实现版本；需要 drain 或保留旧版本可用。

生命周期：discover → inspect → verify trust／contract → authorize install → register → health／refresh → invoke／observe → drain／unregister。

Provider 只能回报 receipt、失败或 Unknown；不能决定授权或成功（RBIC-1200 §5、RBIC-4000 §6）。外部语言使用协议而非 Rust ABI。

### 4.3 CLI 与机器输出

1. stdout 为机器输出、stderr 为人类诊断；`--json` 不混入日志。
2. 退出码稳定且可脚本化；`plan` 不产生业务外部效果；`run` 不自动选择无限制 Mandate。
3. 实时探测若需成本或隐私风险，必须单独授权（dry-run 不隐式执行）。
4. CLI 与 SDK 共用一致语义；TUI／GUI 走同一公共协议，不重复业务规则（Gen IV §31）。

## 5. 错误模型

结构化错误至少包含：`code`、`message`、`source span`（若有）、`retryability`、`correlation_id`。

1. 错误分类与 RBIC-1200 §6 对齐：InvalidInput／Denied／Unavailable／BudgetExceeded／Cancelled／FailedKnown／OutcomeUnknown。
2. 不泄漏密钥、凭据或被拒绝实体的无权细节；脱敏后仍可关联查询（RBIC-5000 V6）。
3. 超时与丢失响应不得被表述为"未执行"；未知结果保持 Unknown。
4. 拒绝不改变状态并在 Trace 留痕；声明的幂等操作可安全重试，其余不得自动重放。

## 6. 版本与兼容

1. 五个独立版本：协议、SDK、语义契约、包、定义 Revision 与执行 ID（RBIC-0001 §4 规则 6）；互不替代。
2. 握手协商版本与特性；未知或不兼容版本返回结构化错误，不静默降级。
3. 运行中 Execution 保持其协议、契约与定义版本；已发生的外部效果不得被重新解释成未发生。
4. pre-1.0 允许快速演进，但必须通过 `schema_version` 显式拒绝不支持的旧定义；必要迁移显式执行并备份。
5. 实现（SDK／Provider／协议适配器）须通过符合性测试；治理与发布政策归 MAS-9000（Planned）。

## 7. 传输适配与安全

1. 本机传输使用 peer 凭据认证；远端使用认证通道与防重放（RBIC-4200）。
2. 帧有明确上限；超限在写入前拒绝；请求／响应按关联 ID 匹配。
3. 取消、超时与背压在一等位置处理；取消传播到相关执行者，但不得伪造停止确认。
4. 凭据通过 secret reference，不写入 Markdown、日志或普通配置；协议不提供任意 Shell 或 SQL 通道。
5. 适配器差异（Unix socket／命名管道／stdio／Fabric）必须报告能力与限制，不隐藏平台差异。

## 8. 不变量

候选、未证明；证明义务属 [RBIC-9000](rbic-9000-formal-properties.md)；符合性证据归 MAS-9000（Planned）。

| 编号 | 不变量 | 展开 |
| --- | --- | --- |
| P1 | 认证即主体：主体由通道认证确定，不信任用户字段 | MAS-2000 R1、RBIC-2200 M4 |
| P2 | 边界复检：敏感调用在各自边界重新校验；客户端不能构造授权对象 | RBIC-2200 §5.4、MAS-1000 K1 |
| P3 | 幂等键：同 key 不同输入拒绝；重放不重复外部效果 | RBIC-1000 I6、RBIC-4000 E5 |
| P4 | 错误不泄漏：不泄露秘密或无权实体细节 | RBIC-5000 V6 |
| P5 | 版本显式：不兼容显式拒绝；运行中执行固定版本 | RBIC-0001 §4 规则 6 |
| P6 | 有界传输：帧、队列、超时与取消均有上限，背压生效 | RBIC-4100 C1、MAS-2000 R4 |

## 9. 失败语义

| 情形 | 协议结果 |
| --- | --- |
| 握手版本不兼容 | 结构化拒绝，说明支持版本 |
| 缺少 peer 认证或身份无效 | 拒绝，不执行 |
| 未授权读取或越权操作 | Denied；不泄露实体细节 |
| 同请求 ID 不同输入 | 拒绝（幂等冲突） |
| 发布 Revision 冲突 | 返回冲突与当前 Revision |
| 帧超限或畸形 | 写入前拒绝／断开并诊断 |
| 超时与响应丢失 | Unavailable 与 OutcomeUnknown 分别表达 |
| Provider 契约版本不匹配 | 拒绝注册／绑定 |
| 能力不支持 | Unsupported，明确诊断 |

## 10. 验收标准

1. 握手与版本协商：不兼容显式拒绝；特性协商可检测。
2. 认证：无 peer 凭据或被伪造主体拒绝；读查询同样授权。
3. 幂等：同 key 重放不重复效果；同 key 不同输入拒绝。
4. 发布：期望 Revision 冲突被拒绝；运行中执行版本固定。
5. 错误：结构化字段完整；脱敏且可关联；超时与未知结果区分。
6. 传输：超限帧在写入前拒绝；取消与背压生效。
7. Provider：manifest 校验、注册不授权、卸载保护运行中版本。
8. 符合性套件可供外部 SDK／Provider 实现运行。

## 11. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | 线格式（JSON／二进制）的选择与演进策略 | MAS-3000 修订 |
| 2 | 外部语言 SDK 的优先级与支持范围 | MAS-8000（Planned） |
| 3 | Provider 注册表的分发与信任链 | MAS-5000（Draft）／MAS-6000（Draft） |
| 4 | 多 Runtime 实例的客户端发现与选择 | RBIC-4200／MAS-2000 |
| 5 | 认证密钥轮换与信任分区 | MAS-4000（Draft） |
| 6 | 定义发布协议与同步的关系 | MAS-7000（Draft） |

## 12. 相关规范

- [MAS-0000](mas-0000-charter.md)、[MAS-1000](mas-1000-core-kernel.md)、[MAS-2000](mas-2000-runtime.md)、[标准索引](README.md)。
- RBIC：[1000](rbic-1000-computational-model.md)、[1200](rbic-1200-operation.md)、[2200](rbic-2200-mandate.md)、[4000](rbic-4000-execution.md)、[4100](rbic-4100-channel.md)、[4200](rbic-4200-distribution.md)、[5000](rbic-5000-observation.md)。
- 现有文档：[适配器协议](../agent-adapter.md)、[架构说明](../architecture.md)、[命名规范](../naming.md)。

## 13. 对齐记录

**来源**：2026-12-07，与 Gen IV 设计文档 §31、§37、§41（公共协议、命名、CLI）及外部 Greenfield 规范 `04-architecture/03-interfaces.md`、`04-architecture/02-rust-workspace.md`、`04-architecture/01-system.md`、`08-ecosystem/01-provider-sdk.md`、`08-ecosystem/02-config-pack-cli.md`（CLI 部分）、`07-storage-security/02-security.md` 对齐（外部材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| SDK 操作集（ValidateDefinition／PublishDefinition／Plan／Start／GetExecution／Cancel／Watch／Reconcile） | 采纳为语义表面；命令名不冻结；现有 CLI 保持兼容 | §4.1 |
| 主体由认证通道确定；读查询同样授权；请求超时≠未发生 | 采纳 | §3 |
| Grant／Reservation 不可由客户端构造；Kernel 拥有状态转换入口 | 采纳 | §3 |
| 结构化错误（code／message／span／retryability／correlation）与脱敏 | 采纳 | §5 |
| Provider manifest 与生命周期；注册不授权；卸载保护 | 采纳 | §4.2 |
| CLI：stdout 机器输出、stderr 诊断、`--json` 不混日志 | 采纳 | §4.3 |
| 五类版本独立；未知版本拒绝；运行中固定版本 | 采纳 | §6 |
| 进程内与 Fabric 调用统一语义、非统一物理路径 | 采纳 | §2 |
| 现有协议 crate 的 v1 有界帧与 attempt 绑定消息 | 作为实现先例与兼容基线，不声称等价完整协议 | §2、§13 |
| 配置与 Pack、存储 schema、界面布局 | 不在本文展开 | MAS-5000（Draft）／MAS-7000（Draft）／MAS-8000（Planned） |
