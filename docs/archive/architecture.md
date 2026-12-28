# mcbtodo 架构

> **历史资料** · 以下保留归档时的原文及当时的规划。操作前请查阅[现行手册](../architecture.md)，其他历史资料见[目录](README.md)。

`mcb` 和 `mcbtodo` 使用同一套命令和 stdio MCP 入口，不带参数时打开 TUI。Linux 上，
`mcbtodo-daemon` 独立运行，管理专注计时、提醒、调度和工作流运行状态。
TUI 退出后后台任务继续运行。Daemon 委派脚本和 Agent 节点给本机
`mcbtodo-worker`，Markdown Vault 仍是业务文档的权威来源。

## Cargo workspace

| 组件 | 职责 |
| --- | --- |
| `mcbtodo-domain` (`crates/domain`) | UUID、Inbox entry、统一 WorkItem 状态、时间语义、日历投影和 WorkUnit DAG。边从前置单元指向依赖它的单元。 |
| `mcbtodo-vault` (`crates/vault`) | Markdown 与 YAML front matter、Inbox/任务/WorkItem 等引用校验、预览和带修订条件的写入。Vault 持有写锁并协调 Markdown 发布与完成事件恢复。 |
| `mcbtodo-workflow` (`crates/workflow`) | 类型化图编译、发布快照、确定性轨迹重放和模拟。文件发布后由摘要标识。 |
| `mcbtodo-meros-adapter` (`crates/meros-adapter`) | 使用 `meros` facade 维护可重建的 WorkUnit 依赖图。LiveGraph 按批次维护状态和直接边。独立的契约 v1 消费者维护完整快照的代次、外部身份目录和墓碑。 |
| `mcbtodo-execution` (`crates/execution`) | Linux Agent 适配器装配、Bubblewrap 脚本沙箱和 `notify-send` 适配器。 |
| `mcbtodo-agent-codex` (`crates/agent-codex`) | Codex app-server 协议、Linux 隔离进程及模型请求转发。 |
| `mcbtodo-plugin` (`crates/plugin`) | 一次性 Agent 插件的有界 stdio 消息契约。由 `mcbtodo-execution` 启动和监督进程。 |
| `mcbtodo-ports` (`crates/ports`) | Agent、本地传输、进程控制、脚本隔离、工作流 Attempt 持久化、完成事件读取、桌面通知和 Provider 选择的业务契约。 |
| `mcbtodo-platform` (`crates/platform`) | 用户路径和配置、Linux Unix socket 客户端及 peer 身份验证。 |
| `mcbtodo-protocol` (`crates/protocol`) | 本机 Unix socket 的计时、日历查询和工作流等请求与响应，以及 Daemon 与单次 Worker 之间有界、带 attempt 身份的消息契约。 |
| `mcbtodo-storage-sqlite` (`crates/storage-sqlite`) | Daemon 使用工作流运行、调度、通知和专注会话的持久化接口。Vault 使用完成意图、提交、游标读取和快照验证接口。SQLite 连接由适配器持有。 |
| `mcbtodo-application` (`crates/application`) | 共享 Vault 命令和查询、工作流 revision 发布与运行决策、提案审阅和执行。默认启用 `meros-graph`，在 Meros Runtime 内串行处理日常查询、业务提交和视图更新。 |
| `mcbtodo-client` (`crates/client`) | 共用的 Daemon 调用、提案文件队列适配器、Agent 配置摘要及少量共用格式化。 |
| `mcbtodo-tui` (`crates/tui`) | 终端会话、按键与命令输入、展示模型、Ratatui 渲染和交互表单。 |
| `mcbtodo` (`apps/mcbtodo`) | 提供 `mcb` 与 `mcbtodo` 两个命令，负责参数解析、默认 TUI 装配、MCP 和备份恢复入口。 |
| `mcbtodo-daemon` (`apps/mcbtodo-daemon`) | 单用户守护进程。管理本地 IPC、Vault 监听、业务服务、计时和提醒，按容量调度工作流并监督 Worker 子进程。 |
| `mcbtodo-worker` (`apps/mcbtodo-worker`) | 按单次 attempt 运行的 Linux Worker。通过受限协议接收固定输入，复用 Agent 与脚本执行适配器，不拥有队列、Vault 或运行数据库。 |
| `mcbtodo-xtask` (`xtask`) | 仓库检查、隔离及 systemd 冒烟测试、发行打包、开发用 AI harness 与 workflow 的选择和准备；仅供仓库开发，不发布到 crates.io。 |

[Linux 桌面客户端](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/gui/Cargo.toml)独立构建，和终端共用领域、平台、客户端和协议库。

Workflow 发布快照 schema 约束编译器语义。`RevisionStore` 校验原始内容的
SHA-256 后，只将快照交给支持该语义版本的编译器。Daemon 运行与备份、恢复的
校验共享此入口。兼容范围和历史 fixture 见[存储与同步模型](storage-and-sync.md#published-workflow-compatibility)。

crate 的完整命名规则见[命名规范](../naming.md)。
所有文档的用途和变更同步规则见[文档索引](../README.md)。

定时规则定义和编译由 `mcbtodo-workflow` 持有。Application 注册时与 SQLite
恢复调度时共用 `Trigger::clock_schedule`，协议使用同一套可序列化类型。
SQLite 将生成运行和推进调度游标放在同一事务内。

默认 TUI 首次启动会调用 `WorkspacePaths::initialize` 准备配置、状态和空 Vault；
显式 `init` 使用同一幂等路径。每次通过平台 API 读取用户配置时，都会检查
`.config` 与 `mcbtodo` 配置目录是当前用户拥有的真实目录，且不允许组/其他用户写入；
`mcbtodo` 配置目录还必须对组/其他用户不可访问。配置文件以 no-follow
方式打开，并检查属主与禁止组/其他用户写入。Unix 上主配置、键位和 Agent
相关配置共用描述符相对的读取实现。主配置与键位文件上限为 1 MiB，Agent
策略与 Codex 配置上限为 64 KiB，并各自执行内容校验。Agent 连接独立校验
socket 和对端身份。
首次初始化的默认配置通过同目录临时文件与 no-replace 原子重命名发布，
避免并发初始化时将暂存文件与正式配置同时保留为硬链接；已存在的有效配置不被覆盖。
`.mcbtodo` 下私有应用目录也检查属主、目录类型和 Unix 权限。首页状态文件仅能
读写为 `state/` 的直接子项；读取采用 no-follow、有界打开并检查属主和权限，
写入通过同目录临时文件原子替换。这些检查不等于
对所有祖先目录竞态、硬链接、任意外部 Vault 或所有运行时文件读写提供完整隔离；
相关限制与后续验收项见[架构验收评估](architecture-assessment.md)。

## 默认工作区的监听与查询

各入口解析 `WorkspacePaths`。Linux Daemon 只管理默认 Vault。
[事件循环](../../apps/mcbtodo-daemon/src/server.rs)处理计时器检查点、已就绪的业务结果、
Worker 和触发器。没有在途业务操作时，循环刷新 Vault 并允许调度器接纳工作流，
之后处理提醒和新请求。计时器查询无需等待在途的 Vault 写入。

[Daemon Runtime](../../apps/mcbtodo-daemon/src/runtime.rs) 启动时先注册监听，再读取提醒。
启用组合视图后，图、日历、大纲和提醒使用同一次观察。只有提醒集合改变才推进提醒代次，
扫描器据此丢弃过时结果。校验失败保留上次有效提醒。即使错误信息相同，继续编辑文件
也会更新 `VaultWatch` 标记。反复查询同一错误不会产生新标记。

Linux 监听器覆盖 `projects`、`work-items`、`calendar`、`time-blocks`、`work-schedule.md`、
`reminders`、`inbox`、迁移目录和 Vault 身份信息。路径明确时按批读取，覆盖中断时
重新核对全库。活动会话还有 30 秒一次的定期核对。显式外部 Vault 的 TUI 在本地监听。

[WorkspaceService](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/apps/mcbtodo-daemon/src/workspace_service.rs) 持有独立的只读
`QueryCache`。`QueryWorkItems`、`Outline`、`Calendar`、`CalendarStream`、
`WorkItemEvidence` 和 `WorkItemHistory` 由连接线程处理。首次查询时才加载快照。
后续读取先检查发布状态、目录身份（规范路径、设备号和 inode）和未消费的文件事件。
校验通过后，多个请求可共用内存快照。文件变化、相关提交或目录重绑使缓存失效。
写锁冲突或未完成的文件发布会阻止读取，校验失败时返回错误。
日历投影使用请求中的时区。

## 工作流与原生 WorkItem

Workflow 的 Action 处理器和 WorkUnit 完成事件触发器使用默认 Vault。Workflow 编译器
从内置 Registry 解析 Action 契约，遍历把绑定的契约交给 Application 的
`WorkflowExecution`。Application 按完整契约选择处理器。`report.create` 生成运行产物，
`task.create@1` 通过共享用例写入 Vault，由 Vault 写锁和修订令牌约束写入。
`task.create@2` 先提交 EffectIntent，再由 Vault 发布稳定 UUID 的 Task，最后将
EffectReceipt 与步骤一起提交。`project.exists` 使用共享查询返回布尔值，
`text.concat` 在内存中拼接字符串。两者的输出随步骤一起提交，并可供下游绑定。
Agent 下游的 Vault 写入必须经直接审批边。Daemon 继续负责 Scheduler、
Worker Supervisor 和 IPC。

在保留上述 v1 解析、编译、发布、审批与 Effect 门禁不变的前提下，`mcbtodo-workflow::v2`
提供显式 v2 类型系统（标量、`Option<T>`、`List<T>`、封闭版本化 `Record<schema@version>`、
`EntityRef<kind>` 与 `ArtifactRef`）、确定性规范编码、受限纯表达式引擎与版本化 v2
Action 契约。`mcbtodo-application::workflow_v2` 通过 `V2ReadContext` 与
`execute_v2_read_action` 提供只读 `work.query@1` 适配：强制校验 `WorkspaceRead`
能力、固定 `as_of` / 时区、有界页（≤50 行、≤32 KiB）与可选 `SnapshotReplay`
指纹，并直接委托 Phase 2 共享 `work_query::query_work_items` 在已验证的只读 `Vault`
快照上投影最小授权字段，供正式 v2 发布与运行时吸收。

WorkItem 2.0 在既有 domain、application、Vault、client/protocol 和 TUI
边界内增加可独立捕获的事项，不建立占位 Project 或独立子系统。其
`mcbtodo.work-item/v2` 文档位于 `work-items/<uuid>.md`，与现有
Project→Task→WorkUnit 文档共用 Vault 的 UUID 去重、revision 和快照加载。
捕获入口支持独立根项、Project 根项和 WorkItem 子项。v1 Task 与 WorkUnit
可作为新子项的父项，旧 WorkUnit 的父项仍须为 v1 Task。Vault 迭代解析
父链，从根项取得有效 Project，并校验引用、父项环和归属。包含关系独立于
依赖与状态。加载、校验及创建 v2 项保留 v1 文档的原始字节。

迁移预览由 CLI 调用 `VaultQueries`，Vault 负责从固定快照投影旧字段、
路径冲突和引用，并委托 SQLite 适配器从临时副本读取完成 journal。预览
保持 Markdown 和运行状态不变，所有工作区历史核对范围见[迁移预览契约](storage-and-sync.md#workitem-migration-preview)。

显式迁移由 CLI 持有 Daemon 与提案队列锁后调用 `VaultCommands`。Vault 写入层
在持锁状态重建预览，并通过同一加载器验证拟议快照。持久化收据与两种文档字节
后，写入层逐项移除 v1 路径并发布 v2。统一加载器检查收据状态，拒绝跨越迁移
边界的读取。恢复可重试已记录的方向，或在核验路径和引用后回滚。工作区历史
核验与恢复契约见[显式迁移](storage-and-sync.md#explicit-workitem-migration)。

CLI 的离线 `sync` 读取和输出有界 JSON 包。Vault 拥有包里的 Markdown 解析、
UUID 和字节 revision 核对、投影验证、写锁以及 WorkItem 目录的批量发布。
应用从已验证的 UUID 解析本地路径。包内 Project UUID 在目标端查找，
并在确认时绑定其本地 revision。详见
[离线 WorkItem 逻辑交换](storage-and-sync.md#offline-logical-workitem-exchange)。

## 执行进程边界

Daemon 为每个 Script 或 Agent 节点的 attempt 启动独立的本机 Worker。
Application 负责运行命令、授权校验、固定 Revision 与轨迹求值、Host 步骤推进、
Attempt 领取及结果判定。Daemon 调度器保有容量和队列轮转，Worker 监督器通过有界
协议发送固定 Revision 的源码字节并验证回帧身份。RunStore 持久化 Started 后，
Daemon 才发送 Start。SQLite 事务核对 attempt 的 run、revision、node、步骤与
epoch，在同一事务提交步骤、工件、预算结算与运行推进。

Daemon 监督子进程、取消并回收 Linux 进程组。Worker 启动时安装父进程死亡
信号并核验 Daemon PID。未决 attempt 会在启动恢复时失效，已释放的工作若
结果不明则记录 `outcome_unknown` 并禁止自动重放。epoch 只约束状态提交，
已发生的外部副作用仍需核对。进程故障的本机测试、打包二进制与替身的覆盖范围
见[架构验收评估](architecture-assessment.md#milestones)。协议与单机目标
见[设计第 11.3 节](../design.md#113-首发-worker-协议与故障边界)。

WorkUnit 完成时，`mcbtodo` CLI 会先核对每条工作流步骤引用的 revision 绑定和已持久化 trace；仅 `trace.status = "succeeded"` 可作为完成证据。失败、跳过、缺失或畸形 trace 在调用应用层写入命令前拒绝，因此不会改变 WorkUnit 状态。

CLI 的 Vault 写命令从已加载快照取得乐观并发控制 token 时使用 application 的 `document_revision_in_snapshot` 投影；写命令仍将该 token 传给 Vault，由 Vault 在 writer lock 下重验。该投影避免适配器直接访问 Vault revision API，也避免为读取 token 加载第二份快照。

焦点报告的 Project 存在性检查、WorkUnit 所属信息和估时现在由 `VaultQueries::focus_report_context` 从同一个已验证快照提供，避免 CLI 在连续查询间读取到不同版本的 Markdown。按日向守护进程读取计时记录、跨日聚合和 Markdown/CSV/JSON 呈现仍属于报告适配器。

## 日常操作

[共享意图与时间解析](../../crates/domain/src/edit.rs)由客户端传给单一服务。Meros Runtime 为同一 Vault 串行提交，[应用层](../../crates/application/src/meros_graph/daily/edit.rs)在锁内快照上解析标题、检查状态和计算忙碌重叠，[Vault](../../crates/vault/src/persistence/daily.rs)校验修订和原区间，发布文档后交给同一观察更新图、日历、大纲、搜索和提醒。预览返回当前版本，确认重新决策。图的状态增量携带工作状态和阻塞标记。日常查询的热日历在投影变化后重排可见日的索引，跨页使用同一顺序。

[今日工作台与计划](../day-plans.md)使用同一个 Meros Runtime 分区。一次工作台查询复用待处理索引、可执行集合和当日日历，按同一观察返回。草稿、选取、预览和发布共用[请求类型](../../crates/domain/src/planning.rs)。[服务](../../crates/application/src/meros_graph/daily/planning.rs)负责提交顺序、定位和订阅更新。[Vault](../../crates/vault/src/persistence/plan/day.rs)按最终选择合并同一工作上的编辑、核对文档、重建必要的依赖图并确认整批差异。预览凭据绑定所见版本，来源标记仅用于显示。

草稿和撤回原文存于本地状态，受同一写锁保护。私有发布记录绑定未决日志。提交与反向提交都走[一次可恢复发布](../../crates/vault/src/persistence/plan/publication.rs)，成功后把同一观察交给活跃消费者。计划目录只读摘要，不消耗工作区监听事件。多机授权、跨工作区迁移和排他性资源预订仍在范围外。

## 适配器边界

`mcb availability` 直接对选定 Vault 查询工作时段、预览和确认独立时间块。
`mcb schedule` 则通过 Daemon 在日常工作上安排时间。
Vault 从 Markdown 投影 `ScheduleSnapshot`。Domain 负责工作时段、周期展开、
DST 及半开区间的规则。`VaultCommands::review_schedule` 产生只读审阅内容，
`commit_approved_schedule` 在取得现有 Vault 写锁后复核并整批发布。
Application 的 `availability_in_snapshot` 和 `time_blocks_in_snapshot` 可由持有
验证后 Vault 快照的适配器复用。Calendar 现有查询包含独立块及其周期发生键。

| 入口 | Vault 访问路径 |
| --- | --- |
| 日常 CLI | `today`、`next`、`show`、`why` 及[日常编辑](../daily-loop.md)使用默认 Linux Daemon，使用工作区时区。读写均不直接打开工作区文档。 |
| Linux 桌面预览 | 独立工程，使用与终端相同的工作项查询、编辑、完成和提交回执。选区、预览表单、快捷键和历史由客户端持有。 |
| 其他 CLI | `validate`、`outline`、`graph`、`vault` 和 `calendar` 默认读取本地 Vault。`projection init-vault-id` 显式写入 Vault 元数据，`projection export` 只读导出契约快照，二者都不打开完成事件数据库。`outline --daemon` 和 `calendar --daemon` 使用 TUI 共用的客户端查询默认 Vault，断连时返回错误，且拒绝与 `--vault` 组合。`calendar --daemon` 限于单日查询。计时、通知和工作流运行命令使用 IPC，工作流校验、模拟和发布通过本地应用用例。 |
| Linux TUI，默认 Vault | 启动时建立服务投影缓存。Month、Week、Day、Agenda、Timeline、大纲、全局搜索、Inbox 列表及分流、Graph 浏览及依赖预览和确认走 IPC。Task 捕获、Project、Deadline 快速创建、全天事件、单次提醒、WorkUnit 时间块和现有截止日期编辑也走 IPC。默认 Vault 的文件监听由 Daemon 持有。 |
| Linux TUI，外部 Vault，以及非 Linux TUI | 使用本地 Vault 投影和可用的前台编辑功能。外部 Vault 没有独立后台服务。 |
| MCP | stdio 通过共享用例读取选定 Vault。提案需人工批准。Linux 默认工作区的[日常工具](../mcp-daily.md)可以查询、预览和保存计划草稿。通过 `--allow-daily-writes` 可在启动时授权单项写入。MCP 不提供整批计划的批准、调整和撤回工具。工作流发布、执行授权和入队仍各有独立入口。 |

`workflow_ipc` 将既有请求、响应和错误类别映射到 Application 的 `WorkflowCommand`、
`WorkflowCommandResult` 和 `WorkflowCommandError`。CLI 提供 `workflow run`、
`inspect`、`resolve`、`runs`、`trace`、`artifact`、`approve`、`reject`、`cancel`、
`authorize-script`、`revoke-script` 和 `schedule`。TUI 的 Workflow 视图提供列表、
详情、逐步轨迹和审批确认，通过共享客户端走同一 IPC。MCP 的工作流写入入口
`propose_workflow_draft` 提交精确快照供人工审查。

业务提案由 [ProposalCore](../../crates/application/src/proposal.rs) 复核审阅记录、推进 `Applying` 并管理回执。
Client 的 `proposal::Queue` 提供文件锁、JSON 存储和备份。Workflow 提案使用审批时显示的精确快照发布。

CLI 和 TUI 共用[客户端 IPC 模块](../../crates/client/src/daemon_client.rs)中的
请求处理。日历、大纲、文档路径、截止日期、Inbox 和依赖图提供类型化调用，
由客户端模块处理 IPC 请求及回执。TUI 的查询缓存存放业务投影，Graph 的行号和
渲染数据由 TUI 转换。TUI 通过该模块判断当前 Vault 是否由 Daemon 管理。
写入处理保留修订冲突、拒绝和提交结果未知的区别。
帧编解码和同用户身份检查由协议和平台层负责。独立日历查询通过 v1 的
`calendar_stream` 命令请求分帧。Daemon 从一次已验证的 Vault 快照投影，
沿原顺序发送整行，每帧 JSON 至多 64 KiB。客户端收到终止帧后才交付完整结果。
旧 `calendar` 命令保留原单帧或超限错误路径。查询由
[Daemon 的请求分派](../../apps/mcbtodo-daemon/src/server.rs)处理。

默认 Vault 的 TUI 浏览日历时，事件循环根据视图和选中日期窗发送读取消息。
更新函数管理投影状态，后台 Effect 执行 IPC，完成后回送结果消息。客户端最多
保留两条在途读取和一个最新待处理窗口。新需求会取消已过时的读取，结果只有在
请求编号、窗口、时区和 Vault 失效代次均匹配时才发布。输入与绘制只读已发布的
投影。退出时发出取消信号并恢复终端。显式写入继续通过原有应用命令验证。
实现见[日历异步投影](../../crates/tui/src/tui/calendar_async.rs)。

WorkItem 的 CLI 创建和 TUI 创建都经共享 Application command，默认
Linux Vault 通过 Daemon IPC 转发该命令，显式外部 Vault 使用本地入口。
Daemon 尝试获取 Vault 写锁，锁被占用时返回 `Conflict`。
Vault 在写锁下检查所选 Project 或父项的 revision。Outline、WorkItem 列表和 UUID 查找
共用身份、有效 Project、直接父项和 revision。创建或读取原生事项不会自动迁移已有 Task 与 WorkUnit。

原生 WorkItem 的估时和单段计划通过共享 Application 命令更新。Vault 写入器在锁内
验证 revision、正整数分钟和时间区间，按字段修改原 Markdown。Vault 在 Outline 的
身份和位置投影上填充估时、活动期、截止期、显式时间块、依赖及已记录的 Workflow
Binding 和 Evidence。CLI 和只读 MCP 的 WorkItem 列表和 UUID 查询复用该详细投影。
Outline IPC 保留原来的精简行，供 TUI 展示。Calendar 将单段计划显示为忙碌时间块，
活动期和截止期为非忙碌信息，显式时间块按自身占用标记显示。

Linux 默认 Vault 的计划更新和 Evidence 查询使用类型化 IPC。Evidence 查询从详细
投影中选取绑定和步骤引用。大型 Evidence 回执按帧传输，客户端收齐才解析。
读取期间遇到写锁冲突，客户端应在写入结束后重新查询。
v1 WorkUnit 完成与重放继续使用原有日志、Workflow Binding 和成功步骤校验。

原生 WorkItem 的直接状态写入与批量状态写入共用 Vault 的
`prepare_work_item_status`。完成与从 `completed` 重开时，状态和有序记录一起
写入同一份 Markdown，并由既有原子替换和 revision 校验发布。`VaultQueries`
从已验证快照的原文 revision 读出记录。外部 Vault 直接调用该查询，Linux
默认 Vault 通过新增的 `WorkItemHistory` 分帧响应读取。TUI 展示本地记录时间及
时区偏移。后续通用事件可从经过校验的状态转移与发布回执接续。

共享 WorkItem 查询直接迭代已验证 Vault 的 UUID 索引。筛选、有限 top-k、
分组和 revision 读取发生在同一个快照上。CLI 本地和 MCP 每次请求加载一次，
外部 Vault 的 TUI 后台线程持有已安装的 `Arc<Vault>`，默认 Linux Vault 的 TUI
与显式 daemon CLI 则走同用户认证的有界连接线程。查询不会占用计时与工作流调度
循环。TUI 每个会话最多有一次在途读取，以代数识别失效响应并按 UUID 恢复选择。
同一快照与时钟产生相同的有序页。现有 Outline、日历、搜索及详细列表仍使用各自
的投影。 [查询契约](../workitem-query.md)

Saved Views 的目录由 `mcbtodo-client` 读取和校验。CLI 与 TUI 用同一个稳定 ID
解析到 Application 的 V1 查询，之后通过原本的本地快照或 Daemon 请求执行。
`mcbtodo-platform` 管理配置路径、所有权、原始字节快照和原子发布。TUI 将快照
绑定到打开的自定义视图，使更新和移除能够检查并发改动。Daemon 仍只接收查询
和时钟。首期布局使用查询页已有的列表和单层分组。
[目录与命令](../workitem-query.md#saved-views)

WorkItem 文字搜索在 Application 中生成 V1 `text` 谓词，CLI 和 TUI
复用同一校验、匹配和排序。属性表单绑定所选查询行的值、UUID 和 revision。
本地入口和 Daemon 路由通过 `VaultCommands::patch_work_item` 提交类型化补丁。
Vault 持有写锁，检查 revision 和字段所属 schema，精确修改标题或 YAML 值，
重新解析并比较完整的类型化记录后才发布。原生计划命令沿用同一个 Vault
写入实现。冲突后 TUI 保留原草稿和所见 revision，并刷新底下的查询。
[编辑契约](../workitem-query.md#编辑单个-workitem)

WorkItem 批量操作、结构移动与恢复由共享 Application 模块
`mcbtodo_application::work_item_batch` 组织。`MarkedTarget::from_page` 与
`Selection::from_pages` / `Selection::from_marked` 将 1–16 个显式 UUID
绑定到各自被标记时的查询页摘要与原观察 revision/归属（支持同一工作区内跨筛选
累计选择，跨页冲突直接拒绝，不静默换用新 revision）；
`VaultCommands::review_work_item_batch` 在只读快照上逐项验证并计算包含
Vault 根路径、查询页摘要、预览行与守卫修订的审批哈希；
`VaultCommands::commit_work_item_batch` 在既有写锁下整批复验后按序发布
原子替换前缀，遇首个失败即止并按 UUID 返回处置回执。CLI 和 TUI 共用该契约，
Linux 默认 Vault 通过加法式 Daemon IPC（`PreviewWorkItemBatch`、
`CommitWorkItemBatch`，写锁被占用时返回 `Conflict`）转发，显式外部 Vault
走本地 Application 入口。状态变更与恢复直接复用 Phase 1 生命周期契约与
依赖完成校验，移动复用领域层级解析器。
[批量与移动契约](../workitem-query.md#批量操作结构移动与恢复)

原生依赖编辑从 CLI 或选中的 Outline 行传入目标 UUID、已读 revision 和带类型的
编辑操作，经 `VaultCommands::edit_work_item_dependency` 进入 Vault 写入器。
锁内快照复用涵盖三种 schema 的依赖验证，写入器在原子替换前复核相关源文件。
默认 Vault 使用独立的 IPC 请求。TUI 保存后走 WorkItem 投影失效与重读流程，
继续按 UUID 定位。旧 Graph 继续使用独立的 WorkUnit DAG 与原有请求。

截止日期表单接收已读出的日期和 revision，表单按键只改变草稿或发出刷新和
提交动作。TUI 交互循环处理打开、刷新和提交，连接会话通过 Daemon 查询和提交，
本地会话通过 Application 执行对应操作。修订冲突后按 `r` 从当前数据来源
重读 revision，保留用户草稿并要求再次确认。见
[表单](../../crates/tui/src/tui/deadline.rs)和
[动作处理](../../crates/tui/src/tui/deadline_io.rs)。

[应用图服务](meros-runtime.md)使用 [Cargo 工作区](../../Cargo.toml) 声明的 `meros` facade。
每个实例有一个有界队列，所有者线程维护 WorkUnit 图、当前日历窗口、大纲和提醒。
[Daemon 业务提交](daemon-submission.md)复用这个分区。日常计划、完成、原生 WorkItem
单项创建、状态、依赖和属性编辑均按队列顺序处理。Vault 持有文件写锁并核验修订。
原生 WorkItem 批量提交使用独立的审阅与逐项回执契约，工作流 `task.create` 使用
Application 的动作处理器。这两条路径经 Vault 写入后由服务重新核对。

WorkUnit 完成标记变化时复核直接后继，改边仍要验证全图无环。大纲有原生 WorkItem
层级且文档变化时，会重新投影完整大纲。增量响应要求客户端窗口及基础版本匹配，
否则发送完整视图。搜索和大纲共用行数据。投影 v1 导出仍独立验证。
详见[多视图测量](vault-views.md)、[原图服务测量](vault-stages.md)和 [Meros 集成](meros-integration.md)。

[计划写入](../vault-plans.md)在同一写锁内合并版本明确的编辑，做一次写前核对。Daemon 在支持的本地文件系统默认核对已知 Markdown、包含空目录在内的目录清单及变更路径。大型清单最多四路并行核对。显式选择 `--managed-writes` 时要求同一 Daemon 独占写入，平时按监听路径核对，保留发布保护。两种策略在覆盖中断时重新读取全库。已缓存响应复用前同时检查前台与会话监听，详见[捕获实验](vault-capture.md)。独立 CLI 和默认会话保持全量核对。多文件替换前持久化决策，协作读取者遇到未完成的决策会停止读取。工作单元增删、路径改名和同项目换父可以按 UUID 更新关系和位置。协议显式传输旧位置与 UUID、新位置和替换行。TUI 和 Daemon 必须一起更新。进程内已确认结果由同一会话共享，独立 CLI 对常驻服务表现为外部编辑。分布式执行仍在设计阶段。

TUI 按查询参数缓存行或错误，
供渲染与选择共用。手动重载、写入后重载或收到 Daemon 变更标记会清除缓存。
服务不可用时这些视图报告错误。日历查询最多覆盖 366 天，包含首尾两天。
`Calendar` 响应超出单帧 64 KiB 时返回错误。`CalendarStream`、大纲、Inbox 和 Graph 可以在同一连接传送
有序多帧，客户端收齐后才交付结果。日常查询已有增量索引。[Linux GUI](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/docs/gui-daily.md) 已接入组合视图。通用服务端推送订阅和
桌面启动器入口仍待实现。帧契约见 [IPC 编解码](../../crates/protocol/src/wire.rs)
与[客户端](../../crates/protocol/src/client.rs)。

## 应用边界的演进

`mcbtodo` 继续作为 Cargo 默认入口，在终端中启动 `mcbtodo-tui`。Linux 默认工作区的
业务读写逐步集中到 Daemon，Vault 继续持有 Markdown 的解析和一致性规则。
TUI 与单独构建的 GPUI 客户端共用面向业务的客户端调用，分别维护导航、选中项、草稿与
渲染。显式外部 Vault 和现有非 Linux 会话保留本地入口，复用 Application
用例。连接模式遇到服务错误时展示连接状态。

连接会话用文档 UUID 向 Daemon 查询当前 Markdown 路径。打开编辑器和恢复终端
由 TUI 负责。本机 IPC 保留原始 Unix 路径字节，搜索列表中的显示路径用于匹配。
手动刷新和 Daemon 变更标记都会使服务投影缓存失效，并按 UUID 或日历实例恢复焦点。
Daemon 每次启动生成新的标记，检测到文件变化后更新标记，包括 Markdown 校验失败时。
客户端以约一秒间隔在后台查询标记，断线和重连也触发刷新。组合视图按窗口与版本更新，
文档写入继续使用所见 revision。显式外部 Vault 由本地监听触发快照重验。
提案的终端审阅与确认由 `mcbtodo-tui` 提供，CLI 共用这一入口。Application 的
`ProposalCore` 在 `ProposalStore` 的独占写入会话中复核完整审阅记录，再提交决定或
返回现有回执。Client 保留 `proposal::Queue` 门面，提供私有 JSON 文件、队列锁、
原子发布和备份接口。CLI 的回执重放和按 UUID 拒绝继续使用原接口。
Vault 在自己的 writer lock 下执行 Markdown 写入及 revision 重验。
TUI 命令注册表判断批准和拒绝的可用性。`pending` 详情支持两个动作，`applying` 详情仅在
提案发布工作流快照时允许重试批准。列表读取失败后清除旧行，只保留所选 UUID 供下一次
成功刷新恢复焦点。

`mcbtodo-tui` 和 `mcbtodo-client` 通过 `mcbtodo-platform` 读取工作区配置。
平台层提供 `codex.toml` 的编解码和校验，供设置界面和 Worker 使用。CLI 的
`doctor` 调用执行层检查安装状态。Agent 启动与沙箱由执行层处理。

当前 TUI 会话负责管理终端、分派动作和
处理编辑器交接。[数据收集](../../crates/tui/src/tui/screen_data.rs)访问当前
视图所需的行和表单上下文，[ScreenModel](../../crates/tui/src/tui/screen_model.rs)
接收这些数据及交互状态。[Ratatui 绘制](../../crates/tui/src/tui/render.rs)
使用模型与主题。连接会话的 Outline 浏览和文档搜索在后台读取。数据无效后，
终端显示加载状态，丢弃过时的响应，并在新行到达时用 UUID 恢复焦点。
Workflow 的分页、轨迹步骤和审批预览共用一个后台读取槽。列表刷新按 UUID 恢复
选择，丢弃在途旧页。Esc、切换选中项或离开视图会使待显示的详情失效。
明确确认后的审批提交也在后台执行，提交期间暂缓后续 Workflow 请求。
回执丢失时显示运行 UUID，并提示查询状态后再决定是否重试。
其他部分视图缓存未命中时仍在终端线程等待 IPC。
见[终端会话](../../crates/tui/src/tui/session.rs)。

### 命令与事件

[TUI Command Registry](../../crates/tui/src/tui/registry.rs) 统一管理提案审阅、全局应用动作、视图切换、菜单入口、创建表单、计时器以及原生 WorkItem 生命周期/Evidence 命令。
稳定 `CommandId` 与描述符统一快捷键、Space、`F4` 上下文菜单、`F5` Command Palette 和 `:` 命令的派发。
纯内存求值检查输入所有者、模式（`Normal`、`Select`、`Insert`、`Command`）、视图、上下文和目标状态，将选中的提案 UUID、当前详情快照或显示的 WorkItem（UUID + revision）绑定到 `Action` 或类型化 `Command`。
`F4` 上下文菜单与可开关的 `F5` Command Palette 共用候选项筛选、动态键位投影与焦点锚点复验；若菜单打开期间焦点或底层快照变化，激活会拒绝执行并提示重新打开。
[模态键位编译器](../../crates/tui/src/tui/keymap/modal.rs) 在保留旧版 `[keys]` 兼容的同时，支持 `[keys.normal]`、`[keys.select]` 及其上下文子表、多键序列解析、前缀/保留键/重复绑定冲突诊断，以及动态帮助与页脚提示投影。表单、挑选器、确认对话框和命令行保留各自局部输入状态。提案队列锁、交互确认、revision 检查与 IPC 仍由原有会话、应用层和客户端路径处理。

TUI 的快捷键、菜单和 `:` 命令逐步映射到同一组类型化动作。比如 `:view workflow`
和视图菜单调用相同的视图切换。`:create` 的各个子命令与创建菜单共享表单入口，
沿用当前日期、选区和所选对象。`:deadline` 与 `Space d` 按焦点 UUID 打开同一个
截止日期编辑表单。Graph 的 `a`、`d` 与 `:graph` 的依赖子命令共用预览入口。
导航、焦点和草稿由各前端维护。比如 TUI 的 `:deadline`
发出打开表单的命令，确认表单后才向应用用例或 Daemon 提交 UUID、日期和审阅时的
revision。桌面端的日期编辑器可设置或清空截止日。终端尺寸变化、文字输入、
文件监听和异步响应由各自的事件处理路径消费。WorkUnit 完成事件记录已发生的
业务事实，可供 Daemon 触发工作流。
见[TUI 命令](../../crates/tui/src/tui/command.rs)。

项目、全天事件、提醒、时间块和任务捕获的服务端调用由 `mcbtodo-client`
转换为协议请求。客户端核对写入回执的对象 UUID，并向前端报告明确拒绝或
需要核对的未知结果。计时操作也由 CLI 与 TUI 共用类型化客户端入口。
Workflow 的列表、运行详情、步骤和审阅决定由 `mcbtodo-client` 映射到协议，
客户端校验运行回执的 UUID 并拒绝原地重复的分页游标。对应的 CLI 运行命令
复用这些操作，完成证据查询复用运行详情和步骤接口。TUI 的日历后台任务携带组合视图请求，回复经共享客户端校验。
列表快捷键与 `:workflow` 子命令共用命令分派。批准和拒绝命令读取选中运行，
由弹窗确认键提交所审阅的决定，Daemon 核验审批凭据。

### 插件扩展

Unix socket、Codex app-server 和 `stdio_plugin` 共用 `AgentProvider` 端口。
`mcbtodo-plugin` 定义单次 Agent 调用的 stdio 契约。Linux Worker 通过
`mcbtodo-execution` 中的适配器，在隔离环境中启动用户显式配置的可执行文件。
握手核对版本和能力，定长前缀限制 JSON 帧大小，请求 ID 关联结果。

宿主在执行前校验授权和 revision，管理预算、期限、取消与进程回收，由 Daemon
校验并持久化结果。派发后无法确认结果时保留 `outcome_unknown`。通用插件发现、
健康检查和重启策略仍属后续设计。配置方式及协议见 [Agent 适配器](agent-adapter.md#stdio-agent-plugin)。

按一条真实的读写路径推进，每阶段校验数据来源、修订冲突、断线行为和现有
快捷键。

1. **表单和客户端。** 截止日期和时间块已分别复用 Daemon 的编辑上下文和
   大纲投影。时间块表单在打开时保存候选行，输入、渲染和提交共用这份快照。
   写入冲突时保留草稿，重新打开表单后可按刷新后的大纲重新选择。启动计时
   和创建提醒也用大纲判定所选对象的类型，读取失败时显示错误。打开编辑器前
   通过服务查询当前文档路径。
2. **查询和呈现。** `ScreenModel` 从内存数据构造。Outline 展示、搜索和选择
   共用后台返回的行。接下来把同样的加载与刷新语义应用于其他投影。
   读取失败可重新加载，提交结果未知时引导用户核对数据。
3. **连接模式的启动和刷新。** 会话启动时选择本地 Vault 快照或服务投影。
   连接模式可在本地 Markdown 校验失败时进入界面，显示服务的查询结果或连接
   状态。Daemon 提供统一的变更信号。客户端主题、按键和窗口
   状态由本机管理。提案队列、Agent 策略和备份各自保有独立权限和一致性边界。

两个 CLI 入口共用 [lib.rs](../../apps/mcbtodo/src/lib.rs) 解析和分派命令。
[日常查询](../../apps/mcbtodo/src/daily.rs) 用本地 socket 提交到 Daemon。调度器将工作区日期固定后再合并相同请求，
[应用服务](../../crates/application/src/meros_graph/daily.rs)在原有 Meros Runtime 分区内取得一次观察，按需建立查询索引并更新已经活跃的视图和提醒。
[完成与批量读取](../complete-pipelines.md)复用这个分区。`done` 隔开写入前后的读取，提交回执与各视图共享同一批变更。
批量读取固定观察版本。日常查询、完成回执和组合视图的超大行可在同一连接内分帧传输，客户端与服务应一起更新。
会话重建时，[解析缓存](../../crates/vault/src/cache.rs)只提供可重新生成的类型化字段。
文件覆盖、修订、依赖图和跨文档约束在本次启动重新确定。详见[重启与日常查询](../recovery-daily.md)。
[批量完成](../done-batch.md)只发一个有界写请求。Vault 在锁内决定顺序、持久化决议、发布文档并整组写入事件。会话在释放写锁前固定提交后观察，各消费者随后更新。Meros 的内存事务和文件恢复具有各自的成功条件。
[依赖详情](../../crates/client/src/daemon_client/dependencies.rs)供 TUI 与 GUI 共用，跨页校验观察版本与目标修订。图和日历有共同的视图版本，详情有独立的日常查询版本。GUI 在后台探测变化标记，不把标记当作文档修订。

本地写入和 IPC 写入共用 `VaultCommands` 与 Vault 的写锁及 revision 校验。
例如 Task 捕获使用大纲行里的 Project revision，Graph 确认与时间块写入
使用所观察的 WorkUnit revision。截止日期表单由服务一次读取原值和 revision，
写入时重验 revision。Daemon 写入尝试遇到锁争用时报告冲突。
单次提醒和时间块以 Daemon 配置时区检查偏移。提交结果不明时，TUI 提示
核对 UUID 或时间范围。Inbox 分流的两文件发布和中断恢复见
[存储与同步](storage-and-sync.md#transactions-and-compatibility)。

其余入口按实际场景共享用例：

| 场景 | 共享边界 | 入口差异 |
| --- | --- | --- |
| Vault 查询 | CLI、MCP 和 Daemon 使用 `VaultQueries` 的拥有型投影。本地 TUI 使用快照投影函数。 | 各入口选择过滤参数、交互方式和输出格式。`doctor` 与 `validate` 共用 `VaultQueries::validate`。 |
| 提案 | `ProposalCore` 统一入队、审阅、决定、`Applying` 恢复规则与幂等回执。 | MCP 可排队提案。CLI 与 TUI 提供人工决定。日常计划走独立的草稿与审阅流程。 |
| Graph Diff | application 负责候选 DAG、预览及发布前验证；Vault 在锁内再次验证并发布。 | MCP 可预览并提交提案；TUI 展示和审批；CLI 暴露相应命令。 |
| iCalendar 导入 | application 对传输无关的事件草稿执行文本约束，Vault 原子发布整批事件。 | RFC 5545 解析和文件读写仅属于 CLI 导入/导出适配器。 |
| 专注报告 | application 从同一 Vault snapshot 提供并校验 Project/WorkUnit 元数据。 | CLI 读取 daemon 计时记录、聚合日期范围并渲染报告。 |

各入口对实际暴露的共享场景补充一致性测试。守护进程的事件分页、SQLite 状态、提案文件队列、协议解码、终端呈现和文件格式解析分别留在其拥有层。

默认 Daemon 只监控默认 Vault，因此 CLI、TUI 与 MCP 在创建提醒前都要求所选 Vault 的 canonical 路径与默认 Vault 完全一致。外部 Vault 的其他前台编辑仍可使用；默认 Vault 的符号链接别名不构成外部 Vault。

## 稳定端口与适配器契约

| 端口 | 生产适配器与调用方 | 契约边界 |
| --- | --- | --- |
| `AgentProvider` | Worker 中的 Linux `UnixSocketAgentProvider` 与 Codex app-server 适配器 | capability、revision、结构化输入、期限和宿主取消状态进入同步调用。输出归一化后由业务层校验。 |
| `LocalTransport` | Linux Unix socket 适配器，供 Worker 连接本地 Agent、CLI 和 TUI 连接 Daemon，以及 Daemon 包装已接收的连接 | 适配器提供系统验证的对端身份、绝对期限和有界读写。调用者授权同 UID 后才传输数据。Daemon 客户端整次批量完成请求使用 60 秒期限，其他请求使用三秒期限。Daemon 保有监听端点、连接授权和请求调度，服务端的请求读取和响应写入各有一秒期限。 |
| `ProcessLauncher` / `ProcessController` | Daemon 使用 Linux Worker 进程控制器 | 启动、退出检查、进程组终止与回收。Daemon 决定何时发布 Started、发送 Start 和接收结果。 |
| `Sandbox` | Worker 注入 `Bubblewrap`，工作流脚本执行路径消费该端口 | 同步执行已发布的脚本与固定可执行字节。适配器负责隔离、执行限额和进程回收。可证明脚本未释放的启动错误以失败步骤记录。释放令牌传输或后续基础设施错误如果导致结果丢失，Daemon 记录 `outcome_unknown`。 |
| `WorkflowRunStore` | Daemon 事件循环调用 `mcbtodo-storage-sqlite::run_store::RunStore` | 单一宿主串行调用。脚本领取和 Agent 带预算领取均走此端口。领取、启动、提交及结束核对 Attempt 身份。轨迹、工件、预算结算和状态推进共同提交。 |
| `WorkflowQueueStore` | Daemon 事件循环调用 SQLite `RunStore` | 在同一读快照计算最早唤醒时间。Worker 忙碌时仍交付到期时钟规则。单次至多推进一个规则，原子提交运行、计数和游标。读取到期运行后仍需经过宿主校验和 Attempt 领取。 |
| `WorkflowScheduleStore` | Daemon 管理命令调用 SQLite `RunStore` | 原子注册规则。停用在写事务内按 UUID 读取最新状态，保留已有运行、回执和计数。宿主负责发布版本校验和完成事件水位。 |
| `WorkflowProgressStore` / `ScriptAuthorizationStore` | Daemon 调用 SQLite `RunStore` | 宿主推进依据带 revision 的运行快照。活跃 Attempt 的结果由 Worker 提交路径推进，宿主仍可请求同节点取消。脚本授权绑定发布 revision 和节点。 |
| `CompletionEventStore` | Daemon 完成事件调度使用默认 Vault 适配器 | 注册读取的水位在锁争用时立即返回 `Busy`。后台读取最多 64 条已提交事实，游标排除起点。 |
| `CompletionDeliveryStore` | Daemon 完成事件轮询器使用 SQLite `RunStore` | 事件循环读取最早的活跃游标。交付方重新核对规则，将运行、去重回执和游标合并在同一事务中。提交失败时从持久化游标重读。 |
| `NotificationStore` | Daemon IPC、提醒扫描和通知调度调用 SQLite `RunStore` | 分页读取、终态水位和持久化提醒 outbox。提醒消息与待投递条目原子创建，工作流终态通知随运行状态提交。 |
| `NotificationSink` | Daemon 投递线程使用 `NotifySend` | 适配器投递单条纯文本通知。成功表示通知程序确认提交。Daemon 通过仓储领取、确认、重试和恢复，故障恢复可能重复投递。 |
| `FocusSessionStore` | Daemon Timer 使用 SQLite `FocusStore` | 原子保存检查点，并按会话开始时间的本地日期生成报告。持久化成功后 Timer 才切换会话状态。 |

Worker 的 Agent 宿主读取用户策略，核对 capability 与 revision，并收紧调用
deadline。`UnixSocketAgentProvider` 负责 socket 路径和同用户身份校验、协议帧
大小、限时 I/O 和响应结构。Daemon 保持预算、幂等、结果提交和
`outcome_unknown` 的所有权。Worker 按授权解析出的路由构造适配器，由适配器在启动
或连接时检查执行条件。连接失败会终止调用。

Daemon 对 Script 和 Agent 使用共享的有界 Worker 槽集合。默认配置为一个槽，
Linux 上 Daemon 启动时读取 `config.toml` 的 `worker_slots`（1 到 4）。启动参数
`--worker-slots` 优先。读取错误会记录在服务日志中，Worker 容量采用默认值，
Vault 校验仍使用原有配置规则。Scheduler 按到期时间及入队顺序分页检查
`pending` 运行，由宿主提供当前时间。运行状态及摘要由
`mcbtodo-workflow` 拥有，IPC 沿用原有 JSON 字段。`Prepare`、`Ready` 和 `Start`
使用同一个五秒握手期限。后台线程写入 `Prepare` 并等待 `Ready`，Daemon
循环轮询握手结果，继续服务 IPC 和计时检查点。Daemon 负责持久化 Started
并发送有界的 `Start`。未完成 `Prepare` 或 `Ready` 的 Attempt 记录为失败。
等待期间接受取消时，仓储在同一事务内作废未 Started 的 Attempt 并提交
Cancelled，Daemon 回收 Worker。持久化 Started 后的发送失败进入
`outcome_unknown`。活跃 Worker 的取消使用有界 `Cancel` 帧，发送失败时
回收进程并记录未知结果。

Daemon 在持久化 Started 后、发送 Start 前确定两类执行期限的共同计时起点。
Agent 使用事务中预留的精确时间额度。脚本使用节点超时加两秒上报窗口，
供沙箱完成清理和返回诊断。额度包含 Start 发送时间。Start 帧传输使用握手、
控制帧与执行截止时间中最早的一项。超过宿主
期限后，Daemon 拒收结果并发送 Cancel。Worker 在两秒内仍未退出时，Daemon
终止进程组。已释放的 Attempt 记为 `outcome_unknown`，释放执行槽并禁止重放。
Daemon 循环取正常轮询间隔和当前监督阶段剩余时间的较小值。发送取消后，
退出宽限期取代执行期限参与唤醒。回收后读取终态期间仍检查执行期限。
进程回收时间取决于操作系统。

Daemon 启动时打开工作流和专注数据库，并向 Runtime 和 Timer 注入业务仓储。
`RunStore` 组合调度、完成事件消费、依赖交付、预算、工件和通知持久化，
保持原有事务范围。`FocusStore` 保存专注会话及中断恢复检查点。计时模式和
实时工时计算由 Timer 管理。
Application 通过 `WorkflowRunCatalog` 查询、分页和幂等入队。SQLite 在写事务中
创建或读取同一 UUID 的运行。Application 校验发布版本，并检查返回的运行与请求
在 revision、计划时间和触发来源上是否一致。
`WorkflowHistoryStore` 返回有类型的轨迹、工件元数据和有界数据块。
`NotificationStore` 提供分页、提醒领取和终态通知水位。通知 DTO 由端口定义，
IPC 沿用已有 JSON。Daemon 的生产依赖无需直接引入 `rusqlite`。
Vault 内的 SQLite 事件日志仍随 Markdown
写入协调，CLI 备份和恢复保留独立的快照校验。
Agent 领取使用宿主从当前修订和步骤历史推导的已执行标记。没有预算账户且已有
Agent 执行记录时，仓储拒绝领取。预算拒绝类型由端口定义，SQLite 适配器
在同一事务内验证步骤数、预留预算并发布领取结果。

`mcbtodo-agent-codex` 实现同一个端口。生产 Worker 支持在策略中显式选择 Codex，
通过 Bubblewrap 启动 app-server，执行协议握手，并把隔离回环上单次有界模型请求
转交给已认证的同用户 Unix 模型服务。Daemon 保留审批及 durable Attempt 的控制权。
Linux AArch64 离线探测覆盖生产链路。`AgentPolicy` 为每个 capability/revision
授权解析唯一 Provider 路由，Worker 只构造被选中的适配器。这个路由边界
只提供选择，不授予 Policy、revision、budget、deadline、cancellation 或最终结果提交
权限。Daemon 的 Worker 执行槽统一限制 Script 和 Agent 的并发。跨请求优先级、
独立资源预算和在线上游凭据仍有各自的验收门禁。
Worker 在共享的 Agent 结果接纳路径执行可选的 `max_output_bytes` 策略。
额度按归一化后的紧凑 JSON `outputs` 对象计 UTF-8 字节。超额结果进入
`outcome_unknown`，Daemon 保留 Attempt 与预算预留。
参见 [Agent 适配器配置](agent-adapter.md#codex-app-server)。

### Provider 路由

当前路由边界由 `AgentPolicy` 和 Worker 共同承担。策略可以在
`[providers]` 中配置 `unix_socket`、`codex` 和 `stdio_plugin`，每个 `[[allow]]` 可以显式指定
Provider。未指定时使用顶层默认 Provider。Worker 在授权后只构造选中的适配器，
由适配器在启动或连接时检查执行条件。Codex 在启动前校验配置绑定的 capability，
Unix socket 将已授权的请求交给通过身份校验的 peer。stdio 插件在隔离进程内
声明能力，Worker 在派发前匹配已授权的请求。Provider metadata
用于描述能力和标识不确定结果。
Linux TUI 可以修改默认 Provider、预览跟随默认路由的授权数，并编辑已有
Provider 的端点路径。两项编辑都通过同一个配置发布入口写入 `agents.toml`，
由配置快照识别并发编辑。显式授权仍通过 `agents.toml` 手工配置。
Provider 失败不会触发隐式 fallback，宿主仍保留 revision 授权、预算预留、
deadline、cancellation、幂等语义、`outcome_unknown` 判断和最终结果提交。

当前路由是同步且按调用创建的边界，没有 Provider fallback、重试或生命周期监督。
SQLite、Sandbox 和 Notification 由各自的拥有层管理。每个 Worker 槽的取消、
进程监督和结果接纳彼此隔离。Daemon 内部 Scheduler 读取
有界的持久队列页，以注入的墙上时钟判断资格，并在 Host、Script、Agent 三类之间
轮转。Host 是可在所有 Worker 槽占满时确定推进的类别，Script 和 Agent 只有在槽可用
时才进入 Claim。页扫描以 `(due_ms,rowid)` 键集续读并冻结插入水位，因此满槽时跨越
被阻塞的 Worker 工作不会领取 Attempt 或预留预算。调度器只选择候选，持久状态、审批、
预算、Completion Event、去重和 Worker 的 Claim → Started → Start 栅栏仍由原有存储和
监督边界负责。
SQLite 负责持久排队，`WorkflowRunStore` 原子预留和结算 Agent 预算。
通用插件协议的发现和生命周期扩展仍需实证。

### SQLite 仓储能力

Daemon 启动时要求 `WorkflowRepository` 保证同一操作内的多记录原子提交，
以及完成事件游标随对应运行和收据持久化。缺少任一保证时，启动错误会指出
后端与缺失能力。SQLite 是目前接入该门禁的后端。

Daemon 作为单写者顺序调用运行仓储。仓储不提供 Watch 或同步导出接口。
事务、数据库版本和备份快照规则见[存储与同步](storage-and-sync.md)。

### 平台验证范围

| 能力 | Linux AArch64 / x86_64 | macOS ARM64 | Windows x64 |
| --- | --- | --- | --- |
| 前台 CLI、Vault 和 TUI | 本地路径和默认 Vault IPC 路径 | 离线前台路径 | 离线前台路径 |
| 私有提案与备份、恢复 | Unix 实现 | Unix 实现 | 明确拒绝。MCP 工具发现仅提供只读工具 |
| Daemon、Worker、IPC 与 systemd 用户服务 | Linux 实现 | 不支持 | 不支持 |
| 工作流 Agent、Bubblewrap 与桌面通知 | Unix socket、Codex app-server、stdio Agent 插件、Bubblewrap 与 `notify-send`，可用性取决于本地配置及环境 | 不支持这些 Linux 后端 | 不支持这些 Linux 后端 |

[CI 配置](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/.github/workflows/ci.yml)包含两种原生 Linux 发行架构、macOS 与
Windows 原生前台测试，以及独立的交叉类型检查。各测试实际覆盖范围与运行记录见
[架构验收评估](architecture-assessment.md#native-ci-verification-follow-up-2026-11-23)。
`notify-send` 的 helper 测试覆盖提交行为。实际桌面通知显示需要桌面会话验收。
Linux Daemon 和 `doctor` 共用通知适配器的会话检测。`doctor` 被动检查当前进程的
会话总线配置和 `PATH` 中的可执行 helper。Daemon 继续在后台队列中按需启动
`notify-send`，提醒 outbox 负责重试及重启恢复。
Linux `doctor` 与执行适配器共用 Bubblewrap、Bash 和 Nushell 的安装预检。
预检检查固定路径、所有权及执行权限。依赖加载、命名空间启动和隔离由实际沙箱执行验证。
macOS 和 Windows 的 `doctor` 明确报告 Linux 专用检查为 `unsupported`，
离线前台功能仍可根据 Vault 自身的校验结果使用。

Linux Daemon 同时接纳最多 16 条本机 IPC 连接。每条连接由独立线程校验 UID 并读写一项请求，请求和响应各有一秒传输期限。额外客户端由内核监听队列承接。连接线程可直接运行只读快照查询。主循环按入队顺序处理组合视图、业务写入和日常查询。相邻的组合视图请求通过版本、窗口、时区和文件监听检查后可以共享结果。写入会截断合并。计时器操作独立调度。事件循环继续监督 Worker、保存计时检查点和调度提醒。

## 数据权威与恢复

| 路径 | 内容 |
| --- | --- |
| `~/.config/mcbtodo/config.toml` | 日历显示时区、首页策略和 TUI 主题。省略字段时使用 `AppConfig` 的默认值。`--timezone` 可覆盖指定客户端的投影时区。 |
| `~/.config/mcbtodo/agents.toml` | 本机 Agent 适配器的能力、发布摘要、调用时限和可选的结果字节额度。 |
| `~/.config/mcbtodo/codex.toml` | 可选 Codex 后端的可执行路径、单一能力、指令与输出 schema。备份恢复后单独配置。 |
| `~/.config/mcbtodo/keymap.toml` | TUI 键位覆盖（支持旧版 `[keys]` 单键映射、模态/上下文多键序列及 `palette` 开关）。 |
| `~/.mcbtodo/vault/` | 默认 Markdown Vault 与该 Vault 的完成事件日志。 |
| `~/.mcbtodo/state/` | 专注与工作流 SQLite 库、已发布 revision、私有提案和本机运行文件。Daemon socket 与进程锁也在此目录。 |
| `~/.mcbtodo/state/last-view` | 仅在 `home_view = "restore_last_view"` 时使用的最近一次正常 TUI 视图。缺失或值未知时从 Month 启动。 |
| `~/.mcbtodo/cache/parsed/` | 可重建的解析缓存。校验密钥单独保存在 `~/.mcbtodo/state/parse-cache.key`。 |
| `~/.mcbtodo/cache/agents/` | `cargo xtask agent` 生成的上下文和经过摘要验证的文档下载缓存。Unix 平台 API 使用目录文件描述符逐级验证并相对已打开目录读写，拒绝静态符号链接、非普通文件、多硬链接和不安全权限；非 Unix fallback 仍使用路径检查。 |

上述配置与应用数据路径固定相对于用户 home；当前实现不读取 `XDG_CONFIG_HOME` 或 `XDG_DATA_HOME` 来重定位。

TUI Settings 是 `config.toml` 中普通偏好的交互式编辑入口。General、
Appearance 和 Linux 专有的 Daemon 分组共用一个 `AppConfig` 草稿和一套字段焦点。时区文本在提交时解析，
校验失败时焦点回到时区字段，便于修正原始输入。保存动作直接从当前草稿生成
配置，平台层使用打开设置时读取的配置作为并发比较基线。
打开子页、保存和重载通过同一个设置命令入口。`keymap.toml` 的键位草稿由
Keyboard 页独立保存。文件发生冲突时，`F5`
从磁盘重建当前页草稿。Agents 页的 `F5` 刷新 `agents.toml` 的路由摘要。
Linux 上从 Agents 按 `F4` 可编辑 `codex.toml`。编辑器与 Worker 共用配置类型
及字段校验，本地安装诊断由显式运行的 `doctor` 提供。运行期间无法读取
`config.toml` 时，仅偏好页不可编辑，
Keyboard 和 Agents 会独立读取各自的文件。启动修复直接使用偏好编辑器。

由 Vault 重建 Inbox 列表、日历、大纲和任务图。CLI `vault capture-inbox` 无需 Project 即可捕获，`vault triage-inbox` 以 revision 条件将条目转换为 Task，保留来源条目及其原始内容。备份范围、恢复与设备间交换见[存储与同步](storage-and-sync.md#backup-versus-multi-device-exchange)。

守护进程重启时，未完成的计时会话保留最后一次检查点并进入 `needs_review`。仍有未决 intent 的 `task.create@2` 由新 attempt 核对 Vault。只有核对通过才能提交 receipt 并继续。已经开始却无法核对的副作用进入 `outcome_unknown`。`mcbtodo workflow resolve <run-id> --outcome completed|failed|not-started --note <说明>` 会向独立审计表写入一次性人工观察，运行生命周期仍保持 `outcome_unknown`。核对不是机器验证，不补造步骤轨迹、不重放任务，也不触发 Dependency 调度；确认未启动时，操作者可另行创建新运行。运行摘要含核对结果、说明与记录时间。运行中的取消请求会尝试中止执行；若取消与活动工作竞争，无论执行端没有返回还是迟到返回结果，Daemon 都不提交该结果、不继续后续节点，而将运行置为 `outcome_unknown`，因为取消请求和进程停止都不能证明外部副作用已撤销。结果写入事务失败时，attempt、产物、轨迹及运行推进一并回滚；运行时随即将仍为 Running 的运行转为 `outcome_unknown`，重启后也不会重放。待定计划与等待人工决策的节点可继续。Dependency 调度只在运行真实进入成功终态的事务内写入下游队列，并按规则和上游运行去重。

完成事件调度在注册时记录默认 Vault 的事件水位。游标交付、事件导入导出
及各库的事务边界见[存储与同步](storage-and-sync.md)。

## 执行与部署

运行绑定发布摘要。脚本的执行许可同时绑定节点与摘要。`mcbtodo-execution` 的 Bubblewrap 沙箱在宿主 Linux 上隔离运行 Bash 或 Nushell，执行配置限制输入、输出、时间与可见资源。`process.exec` 允许节点使用一个图目录内的本机 ELF。发布时将字节写入快照，执行时将其只读挂载到 `/work/executable`。脚本与可执行文件合计上限为 2 MiB，其中脚本合计上限为 1 MiB。Agent 通过同 UID 的本机 Unix socket 接收类型化绑定输入。Agent 的网络和凭据由适配器进程管理。Daemon 通过独立 Worker 启动这些受限执行器并监督结果；仍未验收的进程故障边界见上文及[架构验收评估](architecture-assessment.md)。[Agent 适配器](agent-adapter.md)

GitHub Actions 为两种架构配置原生 Linux runner，执行 `cargo xtask check`、示例 Vault 校验和锁定依赖的发行构建。CI 安装 Bubblewrap 和 Nushell，以覆盖脚本沙箱及其受支持的解释器；从发行包解出应用和守护进程后运行 `cargo xtask smoke --sandbox`，并核对打包的 [systemd 用户服务](../../deploy/systemd/README.md)。可选的 `cargo xtask smoke-systemd` 使用 Bubblewrap 和可访问的 systemd 用户管理器，JSON 校验由 `xtask` 完成。Sandbox smoke 覆盖隔离、Agent 决策和进程中断恢复；它仍是确定性 fixture，不替代真实桌面环境和长期使用验收。

构建与验收由 CI 执行，发布由独立流程授权。发布版本及各渠道状态见
[发行说明](../../distro/README.md#release-status)。第三方材料审查及包元数据
要求见[许可与第三方材料](../licensing.md)和[命名规范](../naming.md)。

TUI 的呈现、导航和焦点规则见 [TUI 设计系统](../tui-design.md)。日历与任务
操作见[用户指南](../../README.md#日历和任务)，交互测试与剩余验收见
[架构验收评估](architecture-assessment.md#milestones)。
