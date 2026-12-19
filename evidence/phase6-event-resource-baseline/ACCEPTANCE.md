# Phase 6 下游验收样本

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline)。当前复测见[工程手册](../../docs/engineering.md)。

`task_a7226fe3ffab` 从 Phase 5 已验收的 Workflow 2.0 SHA 实现事件路由，使用 E01–E09。`task_61b12526360b` 从事件路由验收候选实现资源调度，使用 R01–R07，并在同一个资源候选 SHA 上复跑 E01–E09 和继承的兼容用例。迁移夹具取自 [固定基线报告](REPORT.md) 中的 Rust 测试和合成 Vault。

## 共用输入和证据

- 每例新建临时 home、Vault、journal、workflow DB 和候选诊断目录。Worker 用可阻塞的本地假 Script，Agent 用本地假 provider。记录请求计数与启动次数。Workflow 效果用本地持久标记，每次调用另记一行观察日志，让重复调用和重复提交都可观测。
- 冻结业务时钟 `T=2030-01-02T00:00:00Z`，租约/预算用可推进的测试时钟。以 `U1/U2` 表示实体，`S1/S2/S3` 表示订阅，`E1/E2/E3` 表示事件，`C1/C2` 表示相关链。直接注入时可用 `00000000-0000-4000-8000-000000000NNN`（`NNN` 为三位十六进制）。`U1/U2 = 101/102`，`S1/S2/S3 = 201/202/203`，`E1/E2/E3 = 301/302/303`，`C1/C2 = 401/402`。通过真实命令生成的 UUID 从返回结果捕获，用其验证后续引用。
- 每例记录候选 SHA、配置和命令退出码。保存故障点、重开前后 cursor（含订阅身份）、journal envelope/位置、receipt/run UUID、Workflow step 与效果计数。资源例另存队列、槽计数、attempt/epoch、租约及预算快照。可使用候选 API 或只读 SQL。表内字段是观察项，映射到候选实际 schema。
- 候选故障注入使用一次性副本及可定位的 barrier。到达 barrier 后终止子进程，重开同一个副本，从持久数据和运行结果分别取证。涉及外部效果的例子限定为可检查的本地幂等 adapter，效果键和 receipt 分开观察。

## `task_a7226fe3ffab` 事件与订阅

| ID | 输入和动作 | 可观察证据和准确预期 | 固定 SHA 对照 |
| --- | --- | --- | --- |
| E01 创建、更新、完成 | 用候选业务命令对 `U1` 依次创建（标题 `alpha`）、改为 `beta`、从待办完成，重送最后一次请求或再次完成，提交一次 stale revision 更新。另外在 `U2` 上尝试完成尚有依赖的项。预注册 `S1`，接收 `U1` 的这三类事件。 | journal 中 `U1` 恰有 3 个新 envelope，各具唯一事件 UUID、相同实体 UUID、正确类型和状态/字段变更。业务状态 `beta/completed`，恰有 3 个对应 receipt、run 与效果标记。重复完成和两次拒写无新增事件/效果，拒写后业务字节或逻辑 revision 保持原值。使用 CLI 或业务 API 验证退出状态/错误码。 | `cli-export` 实测只产出合法完成事件；`event-triggers` 实测直接编辑和补证据不投递。创建、普通更新、通用 envelope 和对应自动化是新门禁。 |
| E02 定时触发 | 用 `Schedule` 在 `08:00Z` 发起单次规划，测试时钟先设 `07:59:59.999Z`，随后推进 1ms，重开后重扫同一 occurrence。另设一个只匹配 WorkItem 更新的订阅。 | 边界前 0 run，边界及重扫后合计 1 个相同 ID 的定时 run、一个效果。更新订阅 0 run。记录 schedule ID、UTC due、调度进度，以及候选采用的定时身份。 | `scheduler`、`sqlite-clock-rollback` 实测旧 Interval 的时间边界、missed 策略和事务。新通用 Trigger 的具体装配走候选接口。 |
| E03 重复与冲突 | 一个可匹配 `S1` 的 `E1` 依次送原 envelope、同内容不同传输位置、同 UUID 但修改 payload 的 envelope。前两次之间重开。 | 同内容重送后只有 1 个规范事件、1 个 `(S1,E1)` receipt、1 个稳定 run ID、1 个效果。最后一次报 UUID 内容冲突并能定位 `E1`，原 envelope 和效果不变；若消费通道使用隔离记录，定位至该记录。保存各次 ack、游标和诊断。 | `event-triggers` 实测不同 sequence 同 UUID 只得一个 run；`cli-import` 实测逻辑导入冲突。把冲突检测贯穿通用摄取及业务效果去重是新门禁。 |
| E04 路由事务崩溃 | 从 `S1.cursor=0` 和已持久 `E1@1` 开始。两份独立夹具各强杀一次，分别在插入第一项 dispatch 状态后、提交前，在提交后、给上游 ack 前。均重开并重送 `E1`。 | 第一个副本重开取证时 cursor=0、0 receipt/0 run，journal 保留 `E1`，补投后 cursor=1、1 receipt/1 run。第二个副本重开、重投前即为 cursor=1、1 receipt/1 run，重投保持同一 run ID。最终各执行一次，效果计数 1。 | `event-triggers` 实测 cursor 写 `ABORT` 后重开重试；`sqlite-clock-rollback` 实测时间批次故障。独立进程强杀、提交后未 ack 和持久效果计数是新门禁。 |
| E05 业务效果崩溃 | 使用以 `(run ID, node ID)` 防重的本地效果 adapter。分别在效果事务提交前、效果已提交但 runner 尚未记结果时终止子进程。重开后走候选查询或显式恢复接口，重送原事件。 | 效果提交前副本持久效果为 0，提交后副本为 1。恢复结束各副本恰有 1 个效果和 1 个 run。提交后副本返回同一效果标识，落盘调用观察可区分查询/幂等重入和第二次实际效果。若恢复前 run 为 Unknown，先验证隔离，再显式核对并继续。 | 旧 `result-rollback` 和 Agent 测试保护 Unknown、不自动重跑。适配器幂等恢复、内部效果入口原子发布或预提交事件不外泄，由候选实现并实测。 |
| E06 订阅选择与禁用竞争 | `S1` 匹配 `updated+U1`，`S2` 匹配 `updated+U2`，`S3` 匹配所有更新。送 `E1=updated U1`、`E2=updated U2`，重送 `E1`。读到 `E3=updated U1` 后暂停，在分发提交前禁用 `S1`，再放行旧页。 | 最终 receipt/效果集合严格为 `(S1,E1),(S2,E2),(S3,E1),(S3,E2),(S3,E3)`，先前 run 不撤销，匹配结果绑定各订阅配置的已发布 revision。记录活跃订阅的进度。另起一个 `future-only` 订阅，注册在 `E2` 之后，在 `E3` 之前，断言仅接收 `E3`。 | 旧 `event-triggers` 实测 UUID 匹配、cutoff、重开、64 条不匹配翻页和禁用竞争；同事件可被多个旧规则分别投递由主键和查询推知。类型/实体组合筛选及通用投递身份是新门禁。 |
| E07 历史迁移 | 复用 `vault-v1`、`vault-v2`、`vault-reconcile` 的 DB/Markdown 夹具，保留 pending 原 UUID、引用、observed revision 与证据。补一条已投递历史及其 run/receipt。用 `cli-import` 的方式加入一条外来完成，再新增一条合法本地完成。为候选显式回放建立独立订阅，仅选择新增本地完成这一个 UUID，边界覆盖该位置。 | 比较迁移前后逻辑导出及旧 API，UUID、project/task/WorkUnit 引用、证据、时间、revision 相等，v1 仍无来源，v2 保留来源。旧规则既有 run ID 保持，常规扫描只增加 1 个来自新增本地完成的 run。显式回放的独立订阅也恰生成 1 个 run，第二次回放保持 ID 和效果计数。 | `vault-v1`、`vault-v2`、`cli-import`、`event-triggers` 已运行。候选统一 journal 迁移与显式回放是新门禁。 |
| E08 事件环 | 在测试配置把最大触发深度设为 2，根事件深度 0。`A` 触发发出 `B`，`B` 触发发出 `A`，每次产出新 UUID。投递根 `E1(A,C1)`，重送根和后代，重开后重扫，另投一条独立相关链 `C2`。 | 每条链允许深度 1 和 2 的两次调用，深度 3 被阻断。`C1` 恰有两个 run 和两个效果。诊断能通过 `correlation_id=C1` 查到来源事件 ID、因果父 ID、订阅、触发深度、阈值和阻断原因。无深度 3 run/效果，重放不增加运行计数；`C2` 也各得两个，不被 `C1` 连带阻断。按候选设计记录被拦提案是否入 journal。 | 新门禁。旧完成 journal 无相关/因果链和通用循环诊断。 |
| E09 跨介质恢复 | 对 E01 的一次有效更新或完成，分别在 intent 持久但业务状态未发布、业务状态已发布但事件提交未完成时终止。若候选提供单一原子事务，用事务前后等价故障点。另在支持 Markdown intent 恢复时，恢复前写入第三份合成 revision。 | 未发布例重开后旧状态和 0 个可投递事件，成功重试后才生成 1 个。已发布例恢复到新状态和 1 个关联事件，若 intent 已含 UUID 则保持同一 UUID。第三 revision 产生带对象身份的恢复冲突，保留该编辑且没有幽灵投递。 | `vault-reconcile`、`vault-hot-journal` 实测旧完成的恢复。普通更新/通用 Add/Complete 的进程故障由候选实测。 |

## `task_61b12526360b` 资源、Lease 和预算

| ID | 输入和动作 | 可观察证据和准确预期 | 固定 SHA 对照 |
| --- | --- | --- | --- |
| R01 满槽及独立推进 | 测试配置 `process_slots=1`。用阻塞 Script 占满，排入 64 个需该槽的项，再排 1 个可独立执行的 Host 动作及 1 个 Approval。阻塞期运行调度至处理完可准入的项，然后释放 Script。 | 满槽时 Host 动作效果为 1，Approval 为 `Waiting`，阻塞队列均 Pending，0 新执行 attempt/租约/扣费。释放后活跃 process 总数始终 ≤1，后续成功准入且没有重复 claim。若注册独立 `agent_slots=1`，再用一项 agent-only 请求证明互不阻塞。 | `scheduler` 已实测满槽的跨页 Approval 与释放推进，`agent-budget` 已实测 1/2 槽限制。独立资源和 Host 动作效果计数是新门禁。 |
| R02 公平排队 | `process_slots=1`、`agent_slots=1`。占满 process，按相同优先级和到达时刻序列排 `P1,P2,P3`。排一项仅用 agent 的 `A1`，持续加入 Host 和晚到同类项。逐次完成占槽项，让三次 process 准入可发生。再排一个仅需不存在的 capability 的项，观察候选诊断。 | `A1` 可在 process 仍满时运行。等优先级、需求相同的 `P1,P2,P3` 按入队顺序各获一次准入，三次释放/准入内处理完。积压项在准入前不计费。能力不满足项有明确原因。记录每轮候选/选择/队列等待证据。 | `scheduler` 实测 Host 积压下 Script/Agent 轮转。等优先级公平性与独立资源准入为新门禁，生产优先级政策另按候选配置验证。 |
| R03 续约与过期 | 设测试 `TTL=10s`，`T` 给 A 签发 L1/epoch1。`T+8s` 持有效绑定续约到 `T+18s`。用错绑定续约一次。在 `T+10s` 扫描，`T+18s` 再扫描。B 等同一个槽。 | 错绑定续约被拒，过期点不变。`T+10s` A 仍占唯一槽，B Pending。`T+18s` L1 失效，后续恰释放一个槽，B 得到一个新租约。旧 L1 续约和提交均被拒，记录 expiry、代次、原因和 slot 计数。 | 固定 deadline 的旧 `deadline-fence`、`stuck-worker` 已实测。可续约租约、边界及回收是新门禁。 |
| R04 stale 提交与重开 | L1 正在执行时重开 Runtime 或使其过期。在显式恢复确认原尝试可重试后，让相同节点获取 L2/更高 epoch。分别在 L2 的有效提交前、后重送 L1 成功结果，携带可识别的假 artifact，并尝试旧 epoch 的续约。 | L1 最多留下拒绝诊断，0 step、0 artifact、0 账本和业务效果变化。L2 的有效提交恰有 1 step、1 artifact、1 次可信结算。若没有安全重试证明，保持 Unknown 并用新工作验证槽已回收。观察 attempt/run/revision/node/epoch/lease/步数绑定。 | `sqlite-full-binding`、`sqlite-restart-epoch`、`result-rollback` 实测旧 fencing/隔离。跨 lease、重复回收和显式安全恢复为新门禁。 |
| R05 预算耗尽及原子账本 | 样本配置每 run 的调用限额 2 和执行额度 1000ms。两个独立 run 分别触发调用数耗尽和时间耗尽。调用数例前两次各可信结算 100ms，经过 Approval 和重开后请求第 3 次。时间例第一调用结算 900ms，第二调用阻塞到剩余 100ms 用尽。另在 admission 中注入账本预留后的 attempt/lease 插入失败。 | 次数例只有 2 次 provider 呼叫，账本为 2 次/200ms，第 3 次有明确耗尽诊断。时间例阻塞调用到期被取消或回收，账本上限 1000ms，保留未决消耗并拒绝迟到输出。事务故障后留下 0 新 lease、attempt、扣费和 provider 呼叫，成功重试只计一次。观察候选已声明并强制的各预算维度。 | `agent-budget` 实测旧每 run 4 次/60,000ms、输出字节、旧 claim 及故障回滚。测试值是候选夹具配置，统一账本与其它资源预算为新门禁。 |
| R06 Wait、Approval 与事件恢复 | `process_slots=1` 被 Script 占用时，让 `S1/S2` 各匹配同一 `E1`，分别启动一个到 `T+10s` 的 Wait 和一个 Approval。进入等待后重开，重投 `E1`。推进到 `T+10s−1ms`、`T+10s`，提交一次审批拒绝或批准，再重复提交。 | 有 2 个 receipt 和 2 个 run，两个等待各持久化一次，等待期间各 0 执行 Worker 槽、lease 和扣费。Wait 提前不推进，到期排队或执行一次。Approval 有效决定一次且重复决定无效果。重投 `E1` 后 receipt/run ID 保持，重开不回放已完成节点。到期后若下一节点需要槽，仍按资源准入。 | `scheduler`、`approval` 实测旧审批不占 Worker 和重开恢复。旧图没有通用 Wait，事件与定时唤醒共同恢复是新门禁。 |
| R07 Supervisor 卡死回收 | 单槽 Runner 启动一个回 Ready 后忽略取消、无结果的本地进程。推进测试期限并按候选宽限触发监督回收，同时排一项可处理的 Host 和一个待执行 Script。 | Host 可先推进，卡死进程在配置的回收边界结束，原 run 有诊断和 Unknown 或候选明确的不确定状态，0 结果/效果，待执行 Script 获取一次槽。重开后无孤儿 lease 或双重 claim，旧 Worker 回送仍被 fence。 | `stuck-worker` 实测假进程回收、审批推进和重开隔离。租约关联回收、后续真实准入与事件触发组合是新门禁。 |

候选中使用路线图 §18 的三个切片串联以上样本。Case 1 从创建、更新和完成命令核对历史，Case 3 从同步时钟到审批核对重开，Case 4 用本地 Script/Agent 和人工审阅核对资源、预算和执行证据。记录分支实际选择的 Trigger、Subscription 与 ResourceRequest API，以及测试注入的深度、TTL、优先级和预算配置。
