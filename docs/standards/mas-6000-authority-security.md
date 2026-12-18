# MAS-6000 · Authority & Security 标准（权能、安全及隔离）

> 状态：Draft（基线草案，待逐项确认）  
> 日期：2026-12-07  
> 体系：MAS — mcbtodo Architecture Standards  
> 本文展开宪章 [MAS-0000](mas-0000-charter.md) §3 权威分立与 §6 演进纪律的安全工程：威胁模型、信任边界、授权复检点、隔离与最小权限、秘密与日志、供应链与 AI 安全。语义归 RBIC-2200；Kernel 校验归 [MAS-1000](mas-1000-core-kernel.md)。对齐记录见 §12。

## 1. 职责与范围

**职责**：定义安全工程边界——威胁模型、信任边界、授权在哪些边界复检、隔离与最小权限要求、秘密与日志纪律、供应链与 AI/Agent 安全。

**边界**：

- 授权语义（Mandate、`⪯`、Grant、Permit）归 RBIC-2200；Kernel 的强制点归 MAS-1000；传输认证归 MAS-3000／MAS-4000；包供应链归 MAS-5000；存储加密与保留期归 MAS-7000（Draft）；审批 UX 归 MAS-8000（Planned）。
- 现有 Agent 适配器的对端凭据与授权契约见[适配器协议](../agent-adapter.md)。
- 本文不重复 Kernel 准入规则，只规定安全面的工程要求与验收。

**非目标**：不提供形式化安全证明；不在缺少真实操作系统隔离时宣称任意第三方插件可安全运行；不承诺多租户跨组织隔离。

## 2. 威胁模型与信任边界

**信任边界**：用户／管理员、daemon、worker、外部 Provider、Host、网络、存储、AI／模型、包来源。

**TCB 注记**：Kernel 不是唯一可信基；操作系统、权威存储、可信契约注册与必要适配器同样影响保证。高级 Planner 与 AI 不在 TCB 内。

**威胁与既有控制**：

| 威胁 | 控制 | 限制 |
| --- | --- | --- |
| Scope 扩权 | 成员与授权独立，fail-closed | 不能从名称或 membership 推断权限 |
| 恶意 Provider | 默认进程隔离、最小 OS 权限、受控 IO | 进程隔离不等于 sandbox |
| AI 提示注入 | 结构化建议、独立 Mandate／审批校验 | 不信任模型生成的权限 |
| 数据外发 | artifact／operation egress 授权、目标 allowlist | 加密传输不等于允许传输 |
| 伪造／重放 | 认证通道、epoch、request_id、期限、去重 | 不盲信对端 payload |
| 资源 DoS | 有界队列、限流、配额、取消 | 无底层强制时如实标注 |
| 旧 Attempt | resource-side fence、状态 CAS | 不支持 fence 的外部系统需核对 |
| 日志泄密 | 脱敏、访问控制、保留期 | Trace 默认不保存明文输入 |
| 包供应链 | pin digest、签名／来源检查、权限差异审查 | 签名不证明语义正确 |
| 误配置 | 未知安全关键配置拒绝、不可降级上限 | — |

默认：未知权限拒绝；发现、名称与握手不产生信任；成员关系不产生授权。

## 3. 授权复检点

| 边界 | 复检内容 |
| --- | --- |
| 计划（propose／validate） | 权能需求、Scope、预算、效果与未知效果屏障 |
| 接纳（admit） | 资源容量、类别、单位、拓扑；不超发 |
| 派发（release／dispatch） | Permit、epoch／fence、租约、取消状态；Kernel 规则 |
| 远端 admission | 远端权威独立复核；不信任 Coordinator 预测（RBIC-4200） |
| 敏感 Artifact 读取 | 独立授权；引用不授予读取权（RBIC-4100） |
| 数据外发 | `data_egress` 授权与目的地 allowlist |
| 审批门槛 | 绑定定义／参数／目的地／预算／期限；任一字段变化使审批失效 |

规则：

1. Mandate 在每个边界评估主体、目标、行为、上下文、预算、expiry 与 revocation epoch（RBIC-2200）。
2. 严格不可逆操作要求明确审批，由用户／权威作出；Planner、Provider 与 AI 不能替代。
3. 子委托不能扩大范围或预算；撤销不能撤回已发生效果；未知权限拒绝。
4. 复检是纵深防御：任一边界不得假设其他边界已完成校验。

## 4. 隔离与最小权限

1. 不可信 Provider／Worker 默认进程隔离、最小 OS 权限、受控 IO；进程隔离本身不构成 sandbox。
2. 外部语言插件经受控 stdio／socket 契约；Worker 负责进程隔离与回收，Daemon 掌握结果提交（既有实现纪律）。
3. **无适当隔离时**：首版只允许用户明确授权的受信任 Provider，不宣称能安全运行任意插件。
4. 平台机制按支持等级如实报告（Enforced／Accounted／BestEffort／Unsupported）；Windows／macOS 对应机制需 spike，不把 Linux 某机制笼统推广。
5. 凭据使用 OS credential store 与 secret reference；不写入 Markdown、日志或普通配置；按最小权限授予。
6. 日志与 Trace：关联 ID 可追踪；默认脱敏，不保存完整 prompt、密钥、OAuth secret、敏感正文及无必要个人信息；保留期与访问控制明确。

## 5. 供应链与来源

1. pin digest；校验签名与来源；安装前审查权限差异（MAS-5000 §3）。
2. 签名只证明来源与完整性，不证明语义正确；未受信任的包不在 daemon 内部加载。
3. 信任级别：builtin 由代码评审与符合性测试支撑并仍需契约授权；external 默认 Unknown effect，更强声明需信任策略。
4. 类型标识带命名空间；仿冒名称不构成信任。

## 6. AI 与 Agent 安全

1. 模型输出与工具调用／返回均为不可信输入；只解析结构化结果；限制长度、次数与深度。
2. AI 不能：创建有效 Mandate、放宽预算、审批自己的不可逆效果、改变已发布 Flow、绕过 Provider 限制。
3. 提示注入控制：独立授权校验与审批校验；权限不来自模型文本；不把模型输出当作用户意图的替代。
4. 模型不可用时，确定性 Builder／CLI 路径仍工作；AI 是可选能力（RBIC-1100、RBIC-3100）。

## 7. 不变量

候选、未证明；证明义务属 [RBIC-9000](rbic-9000-formal-properties.md)；符合性证据归 MAS-9000（Planned）。

| 编号 | 不变量 | 展开 |
| --- | --- | --- |
| S1 | 纵深防御：授权在计划、接纳、派发、远端、读取与外发边界复检；单点不构成唯一防线 | RBIC-2200 §5.4、MAS-1000 K1 |
| S2 | fail-closed：未知或未授权一律拒绝 | RBIC-2200 §3.1 |
| S3 | 权限不因来源提升：Provider manifest、AI 建议、成员关系与发现都不授予权限 | RBIC-2200 §2、RBIC-1200 O2 |
| S4 | 最小权限与真实隔离：无适当隔离时不宣称沙箱；支持等级如实 | MAS-0000 C6 |
| S5 | 秘密与日志纪律：脱敏、最小化、保留期；凭据不入普通存储 | RBIC-5000 V6 |
| S6 | 供应链可追溯：digest／签名／权限差异；签名不等于语义正确 | MAS-5000 K5 |

## 8. 失败语义

| 情形 | 处理 |
| --- | --- |
| 未认证请求或伪造主体 | 拒绝，不执行 |
| 未知或无匹配权限 | 拒绝（fail-closed） |
| 委托扩张尝试 | 拒绝 |
| 不可逆操作无审批或审批失效 | 拒绝 |
| 外发不在 allowlist | 拒绝 |
| 旧 Attempt／stale fence | 拒绝权威提交；外部系统不支持 fence 时核对 |
| 伪造事件或重放消息 | 拒绝并留痕 |
| 恶意 manifest 或权限增量 | 拒绝安装／不激活 |
| 提示注入诱导越权 | 授权校验独立拒绝；记录诊断 |
| 平台无所需隔离 | Unsupported，拒绝该执行 |
| 签名／digest 不匹配 | 拒绝 |
| 日志可能含秘密 | 脱敏；严格效果下审计失败 fail-closed |

## 9. 验收标准

1. 负向授权矩阵（T-16 式）：越权、旧令牌、过期审批、恶意 manifest、提示注入、未授权外发、日志脱敏。
2. 复检点：在计划／派发／远端／敏感读取／外发分别构造绕过尝试，必须被拒绝。
3. 隔离：文件／网络／进程边界、进程树清理、输出上限、超时；Unsupported 如实报告且拒绝严格约束。
4. 审批失效：修改定义、参数、目的地、预算或期限后旧审批被拒绝。
5. 秘密纪律：日志与配置不出现凭据；Trace 默认不含明文输入。
6. 供应链：digest／签名校验、权限差异审查、未受信任包不在 daemon 内加载。

## 10. 开放问题

| # | 问题 | 归属 |
| --- | --- | --- |
| 1 | Windows／macOS 隔离机制与能力矩阵 | MAS-6000 修订 |
| 2 | 密钥轮换、信任分区与配对生命周期 | MAS-4000（Draft）／MAS-6000 |
| 3 | 多租户与跨组织联邦的安全边界 | RBIC-4200 研究项 |
| 4 | 审批证据与 UX 的绑定细节 | MAS-8000（Planned） |
| 5 | builtin Provider 的认证／封装与最小化审计 | MAS-6000 修订／MAS-9000 |
| 6 | 安全评审节奏与漏洞处置流程 | MAS-9000（Planned）／SECURITY.md |

## 11. 相关规范

- [MAS-0000](mas-0000-charter.md)、[MAS-1000](mas-1000-core-kernel.md)、[MAS-2000](mas-2000-runtime.md)、[MAS-3000](mas-3000-protocol-sdk.md)、[MAS-4000](mas-4000-fabric-channel-sync.md)、[MAS-5000](mas-5000-pack.md)、[标准索引](README.md)。
- RBIC：[1200](rbic-1200-operation.md)、[2200](rbic-2200-mandate.md)、[4000](rbic-4000-execution.md)、[4100](rbic-4100-channel.md)、[4200](rbic-4200-distribution.md)、[5000](rbic-5000-observation.md)。
- 现有文档：[适配器协议](../agent-adapter.md)、[架构说明](../architecture.md)、[存储与同步模型](../storage-and-sync.md)、[安全策略](../../SECURITY.md)。

## 12. 对齐记录

**来源**：2026-12-07，与 Gen IV 设计文档 §22–26、§35–36、§52（权威分立、授权链、平台支持等级、AI 边界）及外部 Greenfield 规范 `07-storage-security/02-security.md`、`08-ecosystem/01-provider-sdk.md`（信任部分）、`08-ecosystem/03-agent.md`（安全部分）、`10-governance/01-decisions.md` 对齐（外部材料无规范效力）。

| 外部内容 | 裁决 | 落点 |
| --- | --- | --- |
| 信任边界与威胁表（Scope 扩权、恶意 Provider、提示注入、外发、重放、DoS、旧 Attempt、日志、供应链） | 采纳 | §2 |
| Kernel 不是唯一 TCB；OS／存储／契约注册共同影响保证 | 采纳 | §2 |
| 授权复检点（plan／dispatch／远端 admission／敏感读取／外发） | 采纳 | §3 |
| 审批绑定定义／参数／目的地／预算／期限；字段变化即失效 | 采纳 | §3 |
| 子委托不扩张；撤销不撤回已发生效果；未知拒绝 | 采纳 | §3 |
| 进程隔离≠sandbox；无隔离时仅受信任授权 Provider | 采纳 | §4 |
| 平台支持等级如实报告 | 采纳 | §4 |
| 秘密与日志纪律（Trace 默认不存明文） | 采纳 | §4 |
| Provider manifest 是请求；builtin 也需契约授权 | 采纳 | §5 |
| AI 不可创建 Mandate／放宽预算／自批／改已发布 Flow；注入不授权 | 采纳 | §6 |
| 现有 Agent peer 凭据与 worker 隔离机制 | 作为实现先例与迁移基线 | §4 |
| 多租户联邦、密钥轮换细节、审批 UX | 延期，归属见 §10 | §10 |
