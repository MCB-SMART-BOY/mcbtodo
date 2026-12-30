# mcbtodo 架构

[统一蓝图](blueprint-review.md)登记当前交付范围、仍在旧库的功能、原十二步场景和下一个用户目标。修改业务前先确定谁持有根、由谁裁决、哪些窗口需要刷新。完成一个前置时，用户要能核对完成事件、新解锁的工作和其他窗口看到的同一次决定。

本文描述[核心 0.12.0 与 SDK 0.13.0](error-contract.md)。[同一个模型](meros-integration.md)定义实时任务图和导出投影的对象与关系。Desktop 0.13.0 使用工作区 IPC 13。Desktop 0.10.1 使用工作区 IPC 5，配套的核心与 SDK 见[历史版本说明](release-0.9.1.md)。[单根指南](workspace-desk.md)演示实际操作，[架构验收记录](architecture-assessment.md)记录 0.2.3 的历史环境。[产品设计](design.md)和[早期边界讨论](archive/architecture.md)保留设计目标与历史取舍。

## 为什么完成和解锁共用一次决定

在[影展练习](first-project.md)里，核对字幕的人只确认了一件工作。试放员看到的“可以开始”来自同一份前置状态。若每个客户端各改一份清单，断线、换人或撤回后就得再判断哪份清单可信。

1. 提交方带上身份、范围、读到的版本和这次操作的编号。服务核对当前授权和前置关系。
2. [工作区事务](workspace-commit.md)把变化和回执一起保存。即使回包丢了，提交方也能按原请求查证。工作编号无法区分对这项工作做过的多次修改。
3. [读者](workspace-resident.md#两种追赶语义)凭游标更新显示。执行记录、工作状态与日历排期各有自己的用途。撤回完成会改变现在能做的事，仍保留原决定。

这需要有人维护真实的前置关系，并让同一根只有一个持有者。各客户端看到的内容也会因范围和刷新时间而异。未接入的放映设备不会自动停止。更多边界见[授权](scope-authorization.md)、[外部执行](workflows.md)和[存储](storage-and-sync.md)。

## 一个核心程序，多个进程

CLI、Shell、TUI、MCP 和交互式 Agent 使用[按需选择能力的 Rust SDK](client-sdk.md)。服务和宿主命令共用工作区 IPC 13 和 `segments-v2.plan-set-v2.vault-v1.errors-v1`。Worker 私有协议保持 v2，[资料来源](vault-sources.md)单独使用资源协议 v1。在对外契约不变的前提下，核心可独立升级。[各端操作对照表](sdk-consumers.md)说明权限、回执、设备设置和 Markdown 本地与服务接口的归属。

核心只构建一个可执行程序 [mcbtodo](../apps/mcbtodo/src/main.rs)。Linux 上 `mcbtodo serve` 运行[工作区服务](../apps/mcbtodo-daemon/src/lib.rs)，`mcbtodo service install` 安装用户单元。`mcbtodo mcp serve` 继续使用独立的标准输入输出协议。单根、Markdown 和一次性离线命令仍按原有规则选定根与写入者。GUI 使用独立的 `mcbtodo-desktop`，没有把图形依赖链接进核心。

Windows 和 macOS 社区构建中，SDK [为同一进程内的窗口启动并共享核心子进程](../crates/client/src/desk/startup.rs)。[私有管道](../crates/protocol/src/workspace/attached.rs)两端只在父子进程间传递。[子进程](../apps/mcbtodo/src/attached.rs)独占打开工作区，串行调用同一个 `Resident::handle_as`。退出最后一个使用该工作区的窗口并释放连接后，子进程结束。其他进程不能附加到该管道。

Android 正式工作台的[应用内宿主](../apps/android-owner/src/desk.rs)独占打开应用私有目录中的工作区。窗口通过 SDK 共享进程内的 `Attached` 连接，把身份和请求交给同一个 `Resident::handle_as`。提交结果不明确时，宿主停止响应并保留未决请求，待重开后按原请求核对。[本机持有者的快照方法](../crates/application/src/workspace.rs)只能在请求之间使用，工作区 IPC 不接受客户端提供的备份路径。首次打开和迁移发布共用设置锁，旧应用数据与待核对记录的去向见[Android 迁移说明](../apps/android/README.md)。

Linux 上，Markdown 工作流每次尝试都由服务重新执行自身，子进程使用私有管道和独立进程组。执行前交换 Prepare、Ready 和 Start。服务核对自身镜像，安装被替换时拒绝用其他版本派发。升级应先等待在途工作收尾并重启服务。只有需要 Codex 中继的路径把已校验的核心挂载到隔离环境。中继在普通参数解析之前进入，避免把日志写到私有模型流。角色参数只做分派，隔离仍由实际挂载、描述符、进程和授权检查实现。

见[单文件运行验证](single-binary.md)和[用户服务切换说明](../deploy/systemd/README.md)。旧版发布件的安装步骤保留在对应版本说明中。

## 哪些边界已经改变

[根 Scope 与 Vault 格式](vault-standard.md)和[工程架构](vault-architecture.md)已批准。用 `mcbtodo workspace init NAME` 建库。Linux 上遇到单根标记时，Daemon 把独占工作区交给 Meros Runtime。CLI 的日常动作、工作区请求、日历和游标追赶进入同一个 [Resident](workspace-resident.md)。提交决定来自 SQLite。Runtime 负责串行执行和短期变化共享。标题、可执行顺序、日历各自追赶。

[单根工作台](workspace-desk.md)由 [Resident](../crates/application/src/workspace.rs) 统一裁决工作变更和计划。CLI 与 MCP 共享结构化编辑输入。TUI 与 GUI 共享[会话状态和命令](../crates/client/src/desk.rs)，各自处理绘制、输入、焦点和后台请求。根范围与子范围使用同一协议。Scope 决定操作上下文，连接能力和操作者身份分开考虑。[会话凭据](../crates/protocol/src/workspace/access.rs)绑定根和世代。[权限检查](../crates/application/src/workspace/access.rs)由 Resident 在处理请求时执行，每次重新验证当前 User、会话、Scope 和授权路径。管理资格取决于根 Scope 上有效的个人或团队管理授权，使用管理权还需本机绑定或专用管理票据。SQLite 保存授权事实，设备保存凭据和输入程序配置。

[单项执行通道](../crates/application/src/workspace/assigned.rs)用当前主体、工作归属和成员指派核对可执行状态。提交时重新校验版本、前置、当前运行和执行者。经确认的单项成员变更把工作、运行、操作与结果状态写入原回执。跨进程核对时同时检查当前授权、原会话、根和世代。MCP 只提供受限工具，原票据的普通读写能力保持不变。

[本机项目](agent-programs.md)由 Desktop 本人选择。SDK 把程序、目录、身份和会话绑定在一起，显式提问前复核目标。程序沿用本机环境和自身审批。受限连接、独立终端及后台 Worker 各自维持原有执行方式。

Linux 的单根 SQLite 服务默认只接受同一操作系统账号的本地套接字连接。显式启用 [TLS 监听](../apps/mcbtodo-daemon/src/workspace/tls.rs)后，同机其他账号可通过回环地址访问，跨设备成员可访问服务器的网络地址。客户端按票据中的 CA 校验服务器，服务端按票据识别会话。本地与 TLS 请求进入同一工作区队列，出队时按当前权限裁决。交接管理权不会改变进程所属的系统账号或数据库文件的属主。详见[按 Scope 授权](scope-authorization.md)。

工作区计划的创建、采纳和撤回使用[相同的领域裁决](../crates/domain/src/workspace/plans.rs)和持久提交。工作区离线备份和恢复见[换机手册](migration.md)。下文的多客户端架构说明适用于 [Markdown 与事件库](storage-and-sync.md)，两种根分别启动，各自使用自己的备份格式。[双引擎实验](vault-authority.md)仅保留在测试中。

## 日常操作

以 `mcbtodo done --stdin` 为例，在同一命令里完成 A 和依赖 A 的 B，库里还有依赖 B 的 C。

1. [前台](../apps/mcbtodo/src/daily.rs)负责参数、管道和退出码。日常命令使用默认工作区和服务时区。[唯一的终端入口 `mcbtodo`](../apps/mcbtodo/src/lib.rs)，无参数打开 TUI。
2. [Daemon](../apps/mcbtodo-daemon/src/server/ipc.rs)把整批请求交给默认 Vault 的 [Meros Runtime](meros-runtime.md)。这一分区串行更新同一份状态，计时器和其他连接仍能工作。
3. [应用层](../crates/application/src/meros_graph/daily.rs)在一次写入中解析目标。Vault 核对修订和依赖，按前置顺序发布文档与逐项事件。最终解锁集合只列批次外新就绪的 C。B 在批次中途就绪，随后已完成。
4. [视图更新](vault-views.md)复用已验证的结果。文件已发布、视图更新失败时，客户端应重读确认。连接中断也可能发生在写入之后。恢复顺序见[批量完成](done-batch.md)。

## 默认工作区的监听与查询

Linux Daemon 启动时先建立[工作区监听](../crates/vault/src/watch.rs)，再用[同一会话](../apps/mcbtodo-daemon/src/runtime.rs)读取提醒。主循环和会话共用这条事件流。连接线程收发请求和响应，工作区读取在服务端排队。默认启用的 `meros-graph` 让今日工作、工作台、日历和原生 WorkItem 查询都能使用同一份已校验的 Vault。

| 从哪里进入 | 读取或提交路径 | 需要留意 |
| --- | --- | --- |
| `today`、`next`、`show`、`why`、重新安排、完成、计划 | [日常索引与提交](../crates/application/src/meros_graph/daily.rs) | 分页绑定版本，过期后重读。工作台三栏使用同一次观察 |
| TUI 和 GUI 的组合视图 | [Views](../apps/mcbtodo-daemon/src/runtime/views.rs) | 一个活动窗口。图、大纲、日历、提醒共用观察，搜索复用大纲 |
| `calendar`、`calendar export-ical` 与绑定默认库的 MCP `calendar_day` | [日历投影](../crates/application/src/meros_graph/calendar.rs) | 同时区优先复用覆盖请求区间的窗口。不同显示时区从当前观察重新投影 |
| 经 Daemon 查询原生 WorkItem、证据、历史、大纲、收件箱、截止日上下文、文档定位和依赖预览 | [只读请求](../apps/mcbtodo-daemon/src/server/projection.rs)经 [`submit_read`](../crates/application/src/meros_graph.rs) 执行 | 服务先检查参数，随后从本次观察取所需结果。查询也能推进活动视图和提醒 |
| CLI 显式 `--vault PATH calendar`、独立校验、iCalendar 导入、逻辑同步与完成事件交换 | [LocalMarkdown](../crates/local/src/markdown_local.rs) | 核心的 `mcbtodo-local` 按指定路径和时区访问所选库，CLI 处理参数与流式输入输出。外部库不会切换后台提醒或触发器的工作区 |

命令行大纲需显式使用 `mcbtodo outline --daemon` 才经过后台服务。[提交与在途查询](daemon-submission.md)解释哪些请求可以合并。[变化捕获](vault-capture.md)说明外部编辑、受管理写入和重启后各自需要的核对。默认 Vault 按规范路径识别。指向默认根的符号链接仍绑定默认提案、备份和 [MCP 日常工具](mcp-daily.md)，内容树内的符号链接会被拒绝。

## 工作流与原生 WorkItem

**先确定数据模型。** `projects/` 下的 Task 与 WorkUnit 仍承担日常工作和 WorkUnit 完成触发器。`work-items/<uuid>.md` 中的原生 WorkItem 可以独立存在，两类文档共用 UUID 校验和[工作项查询](workitem-query.md)。父子层级、直接依赖、日历占用各有自己的约束。若 B 依赖 A，文档在 B 中列出 A，执行图显示 A → B。调整 A 的截止日不会自动给它占用时间。

**再确定批准对象。** [日计划](day-plans.md)能由 MCP 草拟，用户调整和部分采纳后按当前预览确认。独立的[提案队列](../crates/application/src/proposal.rs)管理提案审阅。Workflow 的发布版本、脚本授权、Agent 授权、运行审批分别检查。修改其中一处不会自动取得其他权限。

[Workflow 编译器](../crates/workflow/src/compile.rs)固化 Action 契约，[WorkflowExecution](../crates/application/src/workflow_execution.rs)执行宿主动作。`task.create@2` 用持久意图与回执核对中断后的本地 Task 创建。另有[类型化 v2 只读动作](../crates/application/src/workflow_v2.rs)在固定时间、时区和能力范围内执行 `work.query@1`。该适配器的测试覆盖范围与已发布 Workflow 的执行范围分开记录。

## 执行进程边界

- [Daemon 主循环](../apps/mcbtodo-daemon/src/server.rs)维护计时器，处理请求、触发器、提醒及运行状态。[调度器](../apps/mcbtodo-daemon/src/scheduler.rs)和 [Worker 监督器](../apps/mcbtodo-daemon/src/worker_supervisor.rs)在同一进程中。退出终端后，已独立启动的服务继续运行。
- Meros Runtime 的所有者是进程内线程。它按分区串行访问图和查询索引。独立分区可以并行，跨进程的文件写入仍遵守 Vault 锁。
- [Worker](../apps/mcbtodo-worker/src/linux.rs)是同一核心程序启动的本机子进程，每次运行一个受监督的脚本或 Agent 尝试。默认一个槽，可配置到四个。子进程通过[执行协议](../crates/protocol/src/worker.rs)返回结果，Daemon 核对尝试身份后提交。取消或重启使旧尝试失去提交资格。
- [Scope Shell](scope-shell.md) 的客户端按[本机程序配置](agent-programs.md)选择协议。OpenCode、Codex 和通用 ACP 按工作区世代、User、Scope、对话和所选连接隔开历史。单轮程序接收本次输入。独立终端交由本人操作，不把屏幕输出解释成结果。工作区所有者明确选择[已有配置](../crates/client/src/desk/agent/native/existing.rs)后，可借助原程序登录对话和起草计划。独立本机模型保留工具审批。两种连接都由当前 User 提交建议，Daemon 分别检查起草与采纳资格。
- [Workflow Agent](agent-adapter.md)由 Worker 发起调用。[日常 MCP](mcp-daily.md)由外部客户端向 mcbtodo 发出工具请求。两条路径的授权和故障处理各自独立。

<a name="cargo-workspace"></a>

## Cargo 工作区

[根清单](../Cargo.toml)列出 19 个成员。目录名省略 `mcbtodo-` 前缀的 crate 使用同一套[命名规则](naming.md)。[桌面客户端](https://github.com/MCB-SMART-BOY/mcbtodo-desktop)在独立仓库维护 Cargo 清单、锁文件、测试及发行流水线。其唯一直接依赖的 mcbtodo 业务包是 [mcbtodo-client](../crates/client/src/lib.rs)，正式版从 crates.io 精确锁定。联调未发布的 SDK 时，按[开发指南](../CONTRIBUTING.md#在本地运行)使用本仓库检出。客户端导出[前端使用的类型](../crates/client/src/model.rs)，负责[识别与打开工作区](../crates/client/src/desk/workspace.rs)、连接和统一提交。底层类型仍来自领域和协议包，修改这些类型时要联合验证。

在[历史桌面版本 0.10.1](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/v0.10.1) 中，[桌面窗口](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/v0.10.1/src/windows.rs)共享事件循环，工作台窗口可以单独关闭。同一个工作区的各窗口共用后台服务，分别从游标刷新。窗口间只传递浏览位置。新窗口不复制正在编辑的表单、Agent 的运行或授权决定。[浏览历史](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/v0.10.1/src/desk/travel.rs)可以重放选区和视图，不会重放提交。各窗口提交仍需经过服务的协议与工作区校验。独立构建只需桌面仓库和注册表依赖。Linux 运行时先连接已有的 IPC 5 服务，需要启动或维护时才查找核心程序。macOS 和 Windows 首次打开工作区时需要满足该契约的本地核心。

| 想修改什么 | 先定位到哪里 | 约束或对应测试 |
| --- | --- | --- |
| 时间、状态、依赖或冲突规则 | [domain](../crates/domain/src/lib.rs) | 修改业务规则后从多个客户端检查同一结果 |
| Markdown、版本、外部变化、发布 | [vault](../crates/vault/src/lib.rs) 与 [storage-sqlite](../crates/storage-sqlite/src/lib.rs) | [存储与恢复](storage-and-sync.md)区分当前文档、历史事件和可重建状态 |
| 用例、日常查询、物化边 | [application](../crates/application/src/lib.rs) 与 [meros-adapter](../crates/meros-adapter/src/lib.rs) | [Meros 集成](meros-integration.md)和[分阶段测量](vault-stages.md) |
| 进程间消息和客户端 | [protocol](../crates/protocol/src/lib.rs)、[client](../crates/client/src/lib.rs)、[platform](../crates/platform/src/lib.rs) | [客户端测试](../crates/client/tests/views_ipc.rs)覆盖分帧和基线 |
| 交互、显示、快捷键 | [CLI 和 MCP](../apps/mcbtodo/src/lib.rs)、[TUI](../crates/tui/src/lib.rs)、[GUI](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/src/lib.rs) | 客户端保留焦点和未提交表单，提交时带上用户看过的版本 |
| 桌面会话 | [SDK 工作台](../crates/client/src/desk/agent.rs)、[Codex](../crates/agent-codex/src/app_server.rs)、[OpenCode](../crates/agent-opencode/src/lib.rs)、[Pi](../crates/agent-pi/src/lib.rs)、[OMP](../crates/agent-omp/src/lib.rs) | 各程序独立解释命令、事件顺序与回执。工作台核对工作区、权限、身份和前台对话 |
| Workflow、扩展与隔离 | [workflow](../crates/workflow/src/lib.rs)、[ports](../crates/ports/src/lib.rs)、[execution](../crates/execution/src/lib.rs)、[plugin](../crates/plugin/src/lib.rs)、[agent-codex](../crates/agent-codex/src/lib.rs) | 测授权失败、已发送但无回执及重启 |
| 检查、打包、冒烟测试 | [xtask](../xtask/src/main.rs) | [依赖维护](dependency-maintenance.md)与[发布流程](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/.agents/workflows/release.md) |

## 平台验证范围

[持续集成](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/.github/workflows/ci.yml)在 Linux AArch64 与 x86_64 检查核心与沙箱，在 Windows 的 x86_64、ARM64 环境运行[原生客户端检查](../xtask/src/engineering.rs)，包括 SQLite 写入与重开、丢失回执后的重试和配套 SDK 的多窗口数据刷新。两个系统均能用 `whoami`、`user list`、`grants`、`session list`、`audit` 核对副本。[恢复检查](../xtask/src/recovery.rs)用同一次构建创建临时工作区，验证备份恢复、原件保护和未知格式拒绝。[发行流程](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/.github/workflows/release-preparation.yml)覆盖上述四种组合。[Mac 源码构建](engineering.md#在-mac-上编译核心)由社区自行验证。桌面仓库[单独构建与验证](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/actions)。SDK 集成测试不覆盖窗口绘制、输入法或系统安装。实际执行结果见对应提交的工作流记录。

Daemon、Worker、systemd、桌面通知适配器和外部 Agent 的运行目标是 Linux。Linux 与 Windows 的桌面通过配套核心处理[单根 SQLite 离线升级、备份和恢复](migration.md)。操作前释放写锁，升级和恢复均写到新目录。Windows 只支持本机 NTFS 卷。Markdown 备份和私有提案仅适用于 Unix。其他移植项目见 [#27](https://github.com/MCB-SMART-BOY/mcbtodo/issues/27)。

## 执行与部署

用 `mcbtodo doctor --json` 排查本机能力，按[部署说明](../deploy/systemd/README.md)配置 Linux 用户服务。更新核心后重启服务，使 CLI 与服务使用同一版程序。先停服务并[备份](storage-and-sync.md#backup-versus-multi-device-exchange)。常见检查和复现实验从[验收记录](architecture-assessment.md)进入。

<a name="适配器边界"></a><a name="应用边界的演进"></a><a name="命令与事件"></a><a name="插件扩展"></a>
<a name="稳定端口与适配器契约"></a><a name="provider-路由"></a><a name="sqlite-仓储能力"></a><a name="数据权威与恢复"></a>

[按原章节标题查阅历史全文](archive/architecture.md) · [工程历史目录](archive/README.md)
