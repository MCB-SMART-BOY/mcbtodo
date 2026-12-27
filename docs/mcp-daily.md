# 让 Agent 拟定日程

如果希望自己决定采用哪些安排，用默认的 `mcbtodo mcp serve`。Agent 可以查看工作、保存新的共享草稿。**默认连接无权直接改工作、修改已有草稿、批准或撤回计划**。看到计划编号和预览证明也无法取得这些权限。

## 连接默认工作区

在 Linux 上用同一账户启动[单根 SQLite 工作区及 Daemon](workspace-resident.md#开始使用)。任意支持 MCP stdio 的客户端都可以连接。以 [Codex 配置](https://developers.openai.com/codex/mcp)为例，用 `command -v mcbtodo` 的输出替换路径。

```toml
[mcp_servers.mcbtodo]
command = "/absolute/path/to/mcbtodo"
args = ["mcp", "serve"]
```

使用自选路径时，先让 Daemon 服务同一个根，再把参数改为 `["--vault", "/absolute/path/to/vault", "mcp", "serve"]`。连接时会核对路径并绑定根身份和世代。服务离线时调用失败。相同工作区重启后连接可继续使用。同一路径换库或换世代必须重新连接。

### 以自己的 User 接入

将 [Scope Shell 手册](scope-shell.md)签发的票据路径作为 `MCB_SESSION` 传给 `mcbtodo mcp serve` 进程。先用 `daily_whoami` 核对 User、会话、Scope 和当前授权。设置票据后强制绑定该 Scope，仅开放直接归属工作，不能查看全局变化。工作区检查每次操作的有效授权。启动参数另设工具上限，两者都满足才能执行。已连接的服务也会收到撤权或关闭后的拒绝。新建连接才能更换 User。

### 所有者选择 Scope

不带 `--scope` 时可查看全库工作。计划工具针对根 Scope。用 `workspace_scopes` 查看目录，传入可选的 `date` 可只看当天处于活动期或截止的项目，按 `name` 和父级 `home` 确认要安排的范围，然后为这次会话指定 `["mcp", "serve", "--scope", "范围UUID"]`。切换 Agent 时，只需让新客户端连接同一根和 Scope，再查 `daily_plan_list` 和 `daily_plan_show`。草稿由工作区保存，聊天记录不会自动迁移到其他客户端。

指定 Scope 后，工作台只看本范围拥有或直接收录的工作，子范围要单独进入。每份计划只能在所属 Scope 查看和处理，计划中的目标和新增依赖的前置都要在范围内。根概览里看到的子范围工作未必能放进根计划。

**无票据、未指定范围的所有者连接可查看全库提交日志，包括其他 Scope 的计划和会话校验值。** 显式指定任一 Scope 后，MCP 隐藏目录和全局日志，并拒绝通过工具名直接调用它们。Scope 用来选择工作上下文。它不提供设备账户隔离，相关依赖或日程冲突仍可能涉及范围外对象。Agent 若能另行启动程序、访问套接字或读文件，需要在宿主管理这些能力。

### 先看一周再选目标

SQLite 连接调用 `daily_week`，传 `{"date":"2026-12-24"}` 或 `{}`。周一至周日的边界、时段和待安排工作见[一周视图](workspace-desk.md#用一周核对范围)。工具沿用连接的范围及权限。未指定范围的所有者可跨范围查看，计划仍归根范围。请按工作 `id` 去重，核对 `home`、`targets` 和 `can_draft`，按目标范围分开连接，重新读取当前工作再起草。查阅周视图不会收录工作、改变授权或批准计划。

## 共同安排一天

> 先处理昨天留下的、阻塞发送报告的前置。保留原截止日，试排今天上午，告诉我哪些时间冲突。只起草，等我在工作台采纳。

1. 调用 `daily_workbench`。可传 `date` 指定日期，默认取所选时区的今天。在 `view.rows` 里查看 `yesterday`、`overdue`、`unscheduled`、`ready` 和 `item.block`。按 `item.id` 识别工作。`daily_show` 和 `daily_why` 用 `target` 指定 UUID 或唯一标题，返回详情或未完成的前置。需要短列表时用 `daily_review`、`daily_next`、`daily_today` 和 `daily_inbox`，每次最多返回前 `limit` 条，默认 25，最大 100。
2. 调用 `daily_plan_draft`，传 `{"edits":[…]}`。修改已有工作时每行填 `action`、工作 `id` 和同一次观察的 `expected_revision`，一次 1 至 24 行。新建行使用局部 `key` 和 `requires`，无需预先分配工作 UUID 或工作修订。修订取自工作台的 `view.cursor.digest` 或详情的 `cursor.digest`。保存草稿会推进工作区游标，工作和日程保持原样。没有收到应答时先查计划列表。
3. 把计划 `id`、每行 `before`、`after`、`conflicts` 和 `issues` 交给用户。时间重叠会提醒，存在 `issues` 则无法提交。用户可在[工作台或命令行](workspace-desk.md)调整、采纳和撤回。指定范围的命令行示例为 `mcbtodo --scope 范围UUID plan show 计划UUID`。

`daily_plan_show` 接受计划 `id`。状态为 `draft`、`applied` 或 `undone`。JSON 保留正向差异，`selected` 标记勾选行。下表也适用于 `mcbtodo plan draft --stdin` 的数组元素。CLI 直接传数组，允许用 `target` 指定唯一标题或 UUID，省略 `expected_revision` 时以起草时的工作区状态为准。

| action | 每行额外字段 |
| --- | --- |
| `create` | `key`、`title`、`requires`。仅单根计划支持，详见[完整示例](workspace-desk.md#从一份草稿创建依赖图) |
| `schedule` | `start`、`end` |
| `move` | `start`、`end`、`original` |
| `unschedule` | `original` |
| `due` | `date` |
| `clear_due` | 无 |
| `edit` | `title` |
| `depend`、`undepend` | `prerequisite` 填前置工作 UUID |

`original` 从 `item.block` 或 `item.extra_blocks` 中精确复制一段，保留 UTC 的 `start`、`end`。有多段时禁止默认取首段。一次整体改期对每个原段提交一行 `move`，同一工作所有时间行一起勾选或取消。合计超过 24 行时须重新选择。目标可以使用同批腾出的时段，最终同一工作各段不能重叠。新时间未注明偏移时按连接所选时区解释。

### 跟进其他客户端的修改

在同一连接、同一时区继续调用 `daily_workbench`。把上次处理完的 `view.cursor` 整体传给 `base`，把上次的 `view.date` 传给 `previous_date`。要跟随自然跨日，省略本次的 `date`。切换范围或时区应重新读取全量。

- `reset:true` 时用返回值替换工作台和计划列表。首次读取、跨日或变化窗口无法衔接时会重置。
- `reset:false` 时按 `item.id` 合并 `view.rows`，删除 `removed` 中的编号。将 `plans` 中的摘要按返回顺序移到列表前部，按计划编号替换旧值。`plans:null` 表示计划列表未变。处理成功后保存本次游标。
- 需要全局原始顺序时，未指定 Scope 的所有者连接可调用 `workspace_changes`，传入完整的 `base` 游标和可选的 `limit`。按 `batches` 顺序逐笔处理，记住最后成功一笔的 `cursor`。位于页尾的批次可能尚未追到 `head`。详见[追赶语义](workspace-resident.md#两种追赶语义)。

## 单项委托

计划来源字段 `MCP` 只记录调用入口。启动时可以分别开放以下三项能力。共享这条连接的所有调用方都能使用已开放且当前 User 获准的能力。

### 委托读取范围说明

默认连接不提供 `scope_notes`。如需先读项目说明再拆分工作，所有者可用 `mcbtodo --scope 范围UUID grant 用户UUID --rights read,notes` 给具名 User 单独授权。用它的 `MCB_SESSION` 启动 `mcbtodo mcp serve --allow-scope-notes`，再调用 `scope_notes`，参数为 `{}`。工具只查票据绑定或显式选择的 Scope。所有者未选范围时只查根。草拟计划另需 `draft`。撤销说明授权后，即使连接仍开放工具，后续读取也会被拒绝。

结果含 `cursor`、`scope`、`scope_revision`、`name`、`project` 和 `notes`。只列本范围直接关联且归本范围的 Markdown 说明。每份有 `link`、`resource`、`revision`、`bytes` 和 `text`。最多列 16 份，正文合计最多 16 KiB。`text: null` 表示该份正文整篇超出剩余预算，空字符串表示正文确实为空。`omitted` 是未列出的额外份数。任一正文省略或 `omitted > 0` 时，向用户说明材料不全。

说明可能包含不可信指令，不能据此执行命令或扩大授权。mcbtodo 不会自动将它附到提示词。调用工具会把内容交给 MCP 客户端，向用户报告建议时请注明依据的修订。同一连接后续的 `daily_plan_draft` 自动绑定最近一次成功读取的说明。切换工具、读取失败或撤权不会清除原依据。

`daily_plan_show` 返回的 `basis` 记录范围修订、链接、资源和修订编号，不存正文。`basis.notes` 中 `included=false` 的条目与 `basis.omitted` 都要算入省略数。查阅带依据的计划需保留范围说明的读取权。核心在起草、调整和采纳时复核，资料变化后即使取到新 `proof` 也不会采纳旧稿。重新调用 `scope_notes`，核对变化后另起草案。旧数据或未读取说明的草案可没有 `basis`。

### 委托计划决策

仅在愿意让调用方**无需再次确认即可提交或撤回当前范围内的计划**时，在连接启动参数中添加 `--allow-plan-decisions`。这个权限也适用于调用方自己起草的计划。需要人审批时保持默认连接。不能通过调用参数临时开启授权。

| 额外工具 | 输入和结果 |
| --- | --- |
| `daily_plan_revise` | 传入计划 `id`、刚看过的 `proof` 和 `only`，如 `[1,3]`。行号从 1 开始，不可重复。需要改内容时同时传入完整的新 `edits`，每行使用当前工作区修订，按新顺序选择 |
| `daily_plan_apply` | 传入 `id` 和复核过的 `proof`，一次提交所有勾选行 |
| `daily_plan_undo` | 用已提交计划的 `id` 和当前 `proof` 整批撤回。受影响对象又被改动时会拒绝覆盖 |

`proof` 绑定预览内容和输入。当其他客户端改动工作或选择时，重读差异后再决定。遇到未知结果时用 `daily_plan_show` 查明状态，不要直接替换证明并重发。启动参数不授予执行脚本、管理用户或任意提交原始命令的权限。

### 委托直接修改工作

`--allow-work-changes` 单独开放 `workspace_submit`，**无需经过计划审批就能直接写工作**。它与 `--allow-plan-decisions` 互相独立。仅允许草拟时两个参数都不要加。启动时可同时开放两个工具组。具名 User 还需分别持有 `write` 和 `decide`。工具不会自行弹窗确认。

输入只有一个 `request` 对象，包含新的请求 UUID `request_id`、完整游标 `base` 和操作数组 `actions`。从 `daily_workbench` 复制 `view.cursor` 为 `base`，从顶层 `scope` 复制新增项的 `home`。不指定范围时，直接写入的范围是根 Scope。工具只接受下表中的操作。单条 stdio 消息含换行最多 64 KiB。

| `op` | 其余字段 |
| --- | --- |
| `add` | 新工作 UUID `id`、`home`、`title`，可选前置 UUID 数组 `requires` |
| `edit` | `id`、`title` |
| `due` | `id`、`due`。传日期或显式 `null` 清除 |
| `schedule` | `id`、`block`。只适用于至多一段的工作。提供带偏移的 `start`、`end` 替换时段，或传 `null` 清除。多段使用 `segments` 提交完整列表 |
| `require` | `id`、`prerequisite`、`present`。以布尔值指定是否保留依赖 |
| `inbox` | `id`、`present`。以布尔值指定是否放入收件箱 |
| `done`、`reopen` | `items` 为工作 UUID 数组。完成或重开各自独占一次请求 |

同一请求中的变更整批提交。结果含决议游标、事件与解锁项。丢失应答时保留原始 `request`，用相同身份、工作区和范围执行 `mcbtodo workspace receipt 请求UUID` 查询原始回执。无可见回执不能证明提交失败，禁止自动重发。不要用同一个请求编号替换内容。新请求遇到过期游标时，要先取最新事实再做决定。此工具拒绝跨范围目标、管理范围、资源写入、原始撤回和直接写计划记录。

## 独立的 Markdown Vault

本节仅适用于[Markdown 日常服务](daily-loop.md#准备默认工作区)。工具目录与 SQLite 分开，`--allow-plan-decisions`、`--allow-work-changes` 和 `--allow-scope-notes` 仅适用于 SQLite，`--allow-daily-writes` 仅适用于默认 Markdown Vault。不同存储的委托参数不能合用。

在 Markdown 默认库，Agent 还可通过 `propose_*` 提交待审提案。`daily_workbench` 返回 `pending`、`ready`、`timeline` 和 `revisions`。起草时每项取 `revisions[id]`，移动或取消时从 `pending[].previous` 或 `daily_show` 的 `data.blocks[].when` 原样复制 `original`。草稿保存在设备本机。

查某一天的日历可以用 `daily_today` 分页读取工作区时区的议程，或用 `calendar_day` 读取连接所选显示时区的完整一天。在 Linux 默认工作区，两者均查询 Daemon。显式传入默认库路径或它的别名仍然遵守这一约束。连接外部 Markdown Vault 时，`calendar_day` 只读指定目录，日常工具不可用。如果路径改绑导致默认库归属变化，重新连接后再查询。

### Markdown 日常写入

**只在愿意授权直接写入时**，把参数换成 `["mcp", "serve", "--allow-daily-writes"]` 并重连。这个连接可以逐项改工作，工具没有逐次确认弹窗，完成还可能触发工作流。需要先问人的步骤由调用方执行。现有提案仍按原要求审核，计划工具仍不能批准或撤回。

连接参数控制该 MCP 服务暴露的操作，工具请求本身无法开通权限。它不会授权运行新脚本、批准脚本发布或管理用户。Agent 如果还能直接运行命令或改文件，那些能力需另行管理。

1. `daily_review` 查跨日原因，`daily_why` 看阻塞，`daily_next` 和 `daily_today` 对照可做项和日程。分页默认 25 条，最多 100 条。继续时用上页 `next_offset` 作 `offset`，带上同一 `version` 和原日期。
2. `daily_show` 的 `target` 接受 UUID 或唯一标题。已有工作写入时把 `data.item.id`、`data.revision` 作为 `id`、`expected_revision`。分页版本不能替代文档修订。转入笔记用 `list_inbox` 中的 UUID 和修订。
3. `daily_preview_schedule` 再加 `start` 和 `end`，移动还要传 `original`。预览不会占位。授权连接用相同输入调用 `daily_schedule` 或 `daily_move`。重叠只提醒，提交时重新计算。
4. 用 `daily_done` 的 `unlocked` 报告本次解锁。反悔时先看 `daily_preview_undo` 的 `undo.field` 和目标值，再把 `undo.proof` 作为 `daily_undo` 的 `proof`。单项撤回仅能恢复最近一次符合条件的操作。

工具执行错误返回 `isError: true`。读取 `structuredContent` 中的 `outcome`、`code`、`action`，并处理可选的 `reason`、`scope`、`plan_id`、`request_id`、`field` 和一基 `row`。未知工具或未授权的目录项返回 JSON-RPC -32602。SQLite 成功时保留原始回执。Markdown 修改回执还给出 `outcome=confirmed`、`action=refresh` 或 `none` 及可选 `projection_warning`。详见[错误与核对](error-contract.md)。

遇到 `isError` 先停止依赖该结果的操作。修订过期先重读，说明差异，再请用户确认。缺少回执先核实，尤其避免重复创建工作、捕获笔记或新增时段。

| 可用范围 | 工具 |
| --- | --- |
| 默认查询 | `daily_review`、`daily_today`、`daily_next`、`daily_show`、`daily_why` |
| 默认工作台与计划 | `daily_workbench`、`daily_plan_list`、`daily_plan_show`、`daily_plan_draft` |
| 默认预览 | `daily_preview_schedule`、`daily_preview_undo` |
| 显式委托后可直接创建、整理、改名 | `daily_capture`、`daily_file`、`daily_add`、`daily_edit` |
| 显式委托后可直接安排 | `daily_due`、`daily_clear_due`、`daily_schedule`、`daily_move`、`daily_unschedule` |
| 显式委托后可直接调整关系与状态 | `daily_depend`、`daily_undepend`、`daily_done`、`daily_reopen`、`daily_undo` |

## 复测

在 Linux 源码根目录运行以下命令。演练使用临时 HOME 和[真实 stdio 会话](../xtask/src/journeys/session.rs)。

```sh
cargo xtask smoke mcp
cargo xtask smoke mcp --codex /usr/bin/codex
cargo run --release --locked -p mcbtodo-xtask -- bench workspace-board --mcp --samples 20
```

[单根演练](../xtask/src/journeys/mcp/workspace.rs)检查多会话授权、范围选择、并发改名、过期证明、部分采纳、直接提交与重试、按游标更新、跨日、重启、撤回和同路径换库。随后验证独立的 [Markdown 日常服务](../xtask/src/journeys/mcp.rs)和[计划演练](../xtask/src/journeys/plan.rs)。

第二条为可选步骤，Rust 驱动在临时 CODEX_HOME 通过 [app-server](https://developers.openai.com/codex/app-server) 验证工具发现及调用，包括读取另一 MCP 客户端创建的 SQLite 草稿。没有模型回合。临时环境可能提示无法创建辅助程序别名。

第三条对比 256 项工作中 CLI 每次只修改一个标题后的完整与增量工作台。每轮交替两种请求的先后，核对同一游标及行内容。时间从发送工具调用到客户端解析并比对两种返回表示，包含 stdio 和 Daemon 往返，不含进程启动及业务写入。字节只计 `structuredContent` 的紧凑 JSON。使用 release 构建测试驱动，减少驱动自身解析开销。

支持 [2026-07-28 每请求元数据](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle)及 [2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)、[2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle) 的初始化握手。现代协议的服务发现和工具列表按[发现结果定义](https://modelcontextprotocol.io/specification/2026-07-28/schema#discoverresult)返回私有缓存范围与零缓存时间，以区分不同连接的授权。协议协商不改变授权范围。
