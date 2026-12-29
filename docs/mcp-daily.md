# 让 Agent 在你指定的范围内工作

「今晚能全片试放吗？」你可以只让助手查进度。它通过 `daily_why` 找到还没完成的「核对字幕」，把工作编号和前置关系交给你。要它亲自核对字幕，就另行指派任务，约好交什么证据、由谁复核。**助手交回结果后，试放仍要等你确认字幕完成。**

第一次使用可先做[影展练习](mcp-first-run.md)。你将在空目录里扮演两方，完成一次查询、确认和撤回。已有项目请按下表选权限，再[连接服务](#连接默认工作区)。如果刚提交的修改没有应答，先[查原回执](#应答丢失时怎么核对)。

这里讲 MCP 客户端通过标准输入输出调用 mcbtodo。[当前组合](compatibility.md#当前组合)是核心 0.12.3、SDK 和桌面端 0.16.0、工作区 IPC 13。下表用于 SQLite。已有 Markdown 目录请直接看[独立的 Markdown Vault](#独立的-markdown-vault)。要从 mcbtodo 启动外部 Agent，见[出站 Agent](agent-adapter.md)。

| 要委托的事 | `mcp serve` 额外参数 | 给具名成员的授权 |
| --- | --- | --- |
| [查工作和前置](#交接与阻塞) | 无 | `read` |
| [起草新计划，等人决定](#先交一份可以拒绝的草稿) | 无 | `read,draft` |
| [参考本范围的说明](#委托读取范围说明) | `--allow-scope-notes` | `read,notes`，起草另需 `draft` |
| [仅为一项工作记录开始、结果或中止](#allow-run) | `--allow-run 工作UUID`，单独连接 | 受派普通成员的 `read,write`，票据只由可信宿主保管 |
| [调整、采纳或撤回计划](#委托计划决策) | `--allow-plan-decisions` | `read,decide` |
| [直接改工作，包括完成、重开](#委托直接修改工作) | `--allow-work-changes` | `read,write` |

工具清单说明这条连接能接收哪些调用。工作区还会逐次检查当前授权。**默认连接也允许有起草权的用户保存新草稿。** 若只允许查询，给助手单独的具名账号，只授 `read`，也要检查它从团队获得的权限。要保留人的决定权，请勿开启上表最后两项。[人主导的工作流程](human-led-work.md)介绍怎样约定验收条件和接管任务。

## 连接默认工作区

在 Linux 上先启动[SQLite 常驻服务](workspace-resident.md#开始使用)，确认它服务于目标工作区。以下是给**本人信任且允许使用所有者权限**的本地客户端的最短配置。没有票据和范围限制时，客户端可以读取全库和提交日志，包含其他项目。给协作者接入时，跳到[具名会话](#以自己的-user-接入)。

以 [Codex 配置](https://developers.openai.com/codex/mcp)为例，用 Bash 中 `realpath "$(type -P mcbtodo)"` 查到的程序绝对路径替换 `command`。

```toml
[mcp_servers.mcbtodo]
command = "/absolute/path/to/mcbtodo"
args = ["mcp", "serve"]
```

如果服务使用自选目录，改为 `args = ["--vault", "/absolute/path/to/vault", "mcp", "serve"]`。服务离线时调用会失败。原库原世代重启后连接可以继续使用。同一路径换库或换世代后，先核实新库，再重新连接。

### 以自己的 User 接入

1. 管理者选定工作区和范围（Scope），按[范围授权手册](scope-authorization.md)给具名用户签发会话。票据文件保存在库外的私有目录。将文件路径通过 `MCB_SESSION` 交给 MCP 服务进程，避免把内容写入聊天、项目配置或日志。
2. 本地票据使用 `--vault "$ROOT" --scope "$SCOPE"`。远端票据使用 `--require-remote --scope "$SCOPE"`，省略 `--vault`。远端调用和回执核对都保留 `--require-remote`，这样缺少远端配置时会停止，避免误用本机库。票据签发后不能切到别的范围。
3. 普通连接先用 `daily_whoami` 比对账号、会话、范围、根和世代，再查授权。任一不符即停止。换账号要重新连接。单项执行连接用 [`run_status`](#让受托者逐步汇报) 核对。其他客户端也可用[范围 Shell](scope-shell.md)检查身份。

### 先交一份可以拒绝的草稿

假设你想让助手提议「备份字幕文件」，由你决定是否加入影展。下面操作会在本机写入用户、授权、会话和草稿。准备好 Bash 和 jq，使用已启动服务的练习库。`ROOT` 是 SQLite 工作区目录，`SCOPE` 是影展范围 UUID。先在**管理终端**核对 `mcbtodo --vault "$ROOT" --scope "$SCOPE" whoami`。本例由未设 `MCB_SESSION` 的本机所有者管理。任一步失败就停下核对已生效的授权和会话，别从头重复创建。

```sh
umask 077
TICKET_DIR=$(mktemp -d) &&
TICKET="$TICKET_DIR/draft.session" &&
USER_ID=$(mcbtodo --vault "$ROOT" user add 影展起草员 | jq -er .id) &&
GRANT=$(mcbtodo --vault "$ROOT" --scope "$SCOPE" grant "$USER_ID" --rights read,draft | jq -er .id) &&
SESSION=$(mcbtodo --vault "$ROOT" --scope "$SCOPE" session open "$USER_ID" --out "$TICKET" | jq -er .id)
```

可信宿主使用上面的票据路径启动服务。手动练习时，可直接在刚才的终端运行下一段。进程会等待输入，按顺序粘贴下面的请求，每行回车一次。最后按 Ctrl+D 结束服务，回到管理终端。

```sh
test -r "$TICKET" && MCB_SESSION="$TICKET" mcbtodo --vault "$ROOT" --scope "$SCOPE" mcp serve
```

支持 MCP 的客户端可按工具名调用。手动测试使用下面三行 JSON-RPC 请求，每次只发一行并核对回复。若当前已有同一提议，先检查已有草稿。**最后一行会写入共享草稿，只发一次。**

```jsonl
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"daily_whoami","arguments":{}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"daily_next","arguments":{}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"daily_plan_draft","arguments":{"edits":[{"action":"create","key":"check","title":"备份字幕文件","requires":[]}]}}}
```

| 应答 `id` | 在 `result.structuredContent` 里核对 |
| --- | --- |
| 1 | `user.id`、`session`、`scope` 应分别对应 `USER_ID`、`SESSION`、`SCOPE`。`cursor.root` 和 `cursor.epoch` 对应目标库和世代。`rights` 应含 `read`、`draft` |
| 2 | `rows` 中列出就绪工作。尚未保存的「备份字幕文件」不会出现在其中 |
| 3 | `status` 应为 `draft`。记下里面的计划 `id`，让人检查差异、冲突和待决定的问题。保存草稿不会新建正式工作 |

若出现 `error`、`result.isError=true` 或缺少预期字段，按[应答核对步骤](#应答丢失时怎么核对)处理。回到管理终端，把 `PLAN` 设为第 3 条应答里的计划 UUID，再读取预览。

```sh
mcbtodo --vault "$ROOT" --scope "$SCOPE" plan show "$PLAN"
```

只有决定采纳时才执行预览给出的 `plan apply` 命令。想保留草稿就停在预览。结束委托前先核对未决写入，再撤销这条授权并关闭本次会话。其他独立授权仍然有效，已提交的内容也会保留。

```sh
mcbtodo --vault "$ROOT" revoke "$GRANT"
mcbtodo --vault "$ROOT" session close "$SESSION"
```

### 交接与阻塞

用 `daily_show` 核对工作 UUID 和归属，用 `daily_why` 查 `rows[].blocked_by`。若 `outside_blockers` 大于零，仍有范围外的前置未完成，即使 `blocked_by` 为空也要等。两个工具的 `target` 都可以填 UUID 或唯一标题。依赖未满足、材料不全或超出授权时，向负责人说明已做了什么、卡在哪里、还需要谁决定。

> 全片试放还在等「核对字幕」。片尾字幕有两版，我已比对到第 86 分钟。请放映负责人确认以哪一版为准。

就绪表示依赖条件允许开工。请另行核对本人是否受派、材料能否使用。普通 MCP 连接不返回执行历史，也不接受 `assign`、`run` 动作。由人[指派执行者](workspace-root.md#指派与实际执行)。需要助手向工作区交回执行结果时，使用[单项执行连接](#allow-run)。

### 所有者选择 Scope

| 所有者要查什么 | 连接方式和限制 |
| --- | --- |
| 找到影展范围 | 未设 `--scope` 时可查全库。用 `workspace_scopes` 核对范围的 `name`、父级 `home` 和编号。可选 `date` 筛出当天处于活动期或截止的项目。此时计划工具只操作根范围 |
| 只安排影展 | 把启动参数改为 `["--scope", "范围UUID", "mcp", "serve"]`，重新连接。工作台显示本范围拥有或直接收录的工作，子范围要单独进入。计划的目标和新增依赖的前置都要对这个范围可用 |
| 换一个客户端继续 | 选择原工作区、原范围，用有权查看的账号查 `daily_plan_list` 和 `daily_plan_show`。草稿保存在工作区，聊天记录不会随之迁移 |

指定范围后，MCP 隐藏目录和全局日志，直接按名称调用它们也会被拒绝。范围用来选择工作上下文，相关依赖或日程冲突仍可能涉及范围外对象。普通具名会话按票据范围查看直接归属的工作，不能读取全局变化。若助手还能另行运行命令、访问套接字或打开文件，需要在宿主管理这些能力。

### 先看一周再选目标

调用 `daily_week`，传 `{"date":"2026-12-24"}` 或 `{}`。在[一周视图](workspace-desk.md#用一周核对范围)核对周一至周日的时段和待安排工作。同一项工作按 `id` 识别，检查 `home`、`targets` 和 `can_draft`。按目标范围分别连接，重读当前工作再起草。未指定范围的所有者可以跨范围查看，但根概览里看到的工作未必能放进根计划。

## 共同安排一天

> 请把昨天没完成的「核对字幕」试排到今天上午。保留截止日，列出冲突。只交草稿，等我在工作台决定。

1. **查现状。** 用 `daily_workbench` 选 `date`，省略时取所选时区的今天。在 `view.rows` 看 `yesterday`、`overdue`、`unscheduled`、`ready` 和 `item.block`。按 `item.id` 找到字幕，必要时用 `daily_why` 追查前置。短列表 `daily_review`、`daily_next`、`daily_today` 和 `daily_inbox` 只取前 `limit` 条，默认 25，最大 100。
2. **拟改动。** `daily_plan_draft` 的 `edits` 数组一次接受 1 至 24 行。修改已有工作，每行填 `action`、工作 `id` 和 `expected_revision`。修订取自刚读到的 `view.cursor.digest` 或详情的 `cursor.digest`。没有时段就用 `schedule`，有时段要调整则用 `move` 并带原段。新建工作用局部 `key` 和 `requires`，无需先分配工作编号。
3. **交给人。** 保存草稿会推进工作区游标，工作和日程保持原样。把计划 `id`、每行 `before`、`after`、`conflicts` 和 `issues` 交给负责人。时段冲突会提醒，存在 `issues` 时不能提交。人可在[工作台或命令行](workspace-desk.md)调整、采纳和撤回。若起草未收到应答，先查计划列表。

`daily_plan_show` 接受计划 `id`。状态为 `draft`、`applied` 或 `undone`。JSON 保留正向差异，`selected` 标记勾选行。下表也适用于 `mcbtodo plan draft --stdin` 的数组元素。CLI 直接传数组，允许用 `target` 指定唯一标题或 UUID，省略 `expected_revision` 时以起草时的工作区状态为准。

| action | 每行额外字段 |
| --- | --- |
| `create` | `key`、`title`、`requires`。只用于 SQLite。前置填已有工作 UUID 或同一份草稿内的 `@key`，可引用后面的新建行。详见[完整示例](workspace-desk.md#从一份草稿创建依赖图) |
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

下面三个启动参数可以分别启用。计划来源 `MCP` 只记录调用入口，权限取决于当前用户和连接。每个共享此连接的调用方都能使用相同的工具和权限。只想让受派人交回一项结果时，跳到 [`--allow-run`](#allow-run)。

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
| `segments` | `id`、`blocks`。按顺序提供所有要保留的时段，含原首段在内最多 32 段。每段带 `start` 和 `end`，各段不能重叠。`[]` 会清空全部时段 |
| `require` | `id`、`prerequisite`、`present`。以布尔值指定是否保留依赖 |
| `inbox` | `id`、`present`。以布尔值指定是否放入收件箱 |
| `done`、`reopen` | `items` 为工作 UUID 数组。完成或重开各自独占一次请求 |

通用 `request` 不绑定登录账号或所选范围。提交前独立核对会话、根、世代、Scope 及完整动作是否仍符合原意。超长输入直接报错，不能截短后当作同一次确认。

同一请求中的动作整批提交，结果含提交游标、事件与解锁项。此工具拒绝跨范围目标、范围管理、资源写入、原始撤回和直接写计划记录。丢失应答先[查原请求](#应答丢失时怎么核对)。

## allow-run

你把「核对字幕」交给某个成员，要求它报告不一致的时间码，由你检查后决定是否通过。给它一条绑定这项工作的连接，只能看本项就绪状态、开始、交回结果、中止和核对回执。它不能在这里列举其他工作、改派、复核、完成工作或调用计划工具。

想从空库试一次，可以跟着[影展练习](mcp-first-run.md)做，后半段有[从指派到待审的完整命令](mcp-first-run.md#让助手交回待审结果)。已有指派时跳过下面的指派命令，先查明谁是执行者和复核人。

### 谁保管票据

仅适用于 SQLite。所有者用 `member` 将工作明确指派给一个有 `read,write` 的普通具名 User，在工作的归属 Scope 签发会话。不能使用管理身份、同名的 `agent` 或 `person` 标签、仅收录该项的其他范围或其他成员的指派。

**票据交给可信宿主保管，执行者只接触 MCP 输入输出流。** 票据本身在其他客户端仍有一般读写权限。不要把它、宿主环境、任意命令执行入口或未筛选的文件访问权一并交给只受托执行的 Agent。相同操作系统账号下的两个进程不能提供账户隔离。若执行者还能读取票据、启动另一个客户端或操作工作区文件，这五个工具的限制无法约束那些路径。需要强隔离时请分开系统身份与文件访问权。

### 人先选定执行者和工作

由管理者在自己的终端核对 `ROOT`、`SCOPE`、工作 `WORK` 和执行者账号 `MEMBER`。本地示例使用已在归属范围获得 `read,write` 的普通具名成员，由指派人复核。先授予必要权利，再指派。核对 `rows[0].item` 下的 `id`、`home` 和现有指派。运行中不能改派。需要管理其他成员或签发票据时见[按 Scope 授权](scope-authorization.md)。

```sh
mcbtodo --vault "$ROOT" --scope "$SCOPE" show "$WORK" --json
```

在原管理终端准备指派。以下命令只生成请求，使用 `jq` 提取编号并显示内容。准备请求时不会修改工作。

```sh
ASSIGN=$(mcbtodo --vault "$ROOT" --scope "$SCOPE" --prepare workspace assign "$WORK" "$MEMBER")
ASSIGN_ID=$(printf '%s\n' "$ASSIGN" | jq -er .request_id)
printf '%s\n' "$ASSIGN" | jq .
```

核对 `base.root`、`base.epoch`、工作 UUID、执行者和复核人。此操作会替换全部指派角色，示例会清空观察者。需要保留观察者时，在准备命令后为每位成员加上 `--observer 成员UUID`。请求不绑定登录身份或范围，提交和核对回执时要用原身份和原 Scope。保存完整请求和 `ASSIGN_ID`，**只有确认指派内容后才提交一次**。

```sh
printf '%s\n' "$ASSIGN" | mcbtodo --vault "$ROOT" --scope "$SCOPE" workspace apply
```

核对回执的 `request_id` 与 `ASSIGN_ID` 一致，并记下 `commit`。若应答丢失，由原管理者在原范围查 `mcbtodo --vault "$ROOT" --scope "$SCOPE" workspace receipt "$ASSIGN_ID"`，未确认就停在这里。

确认指派后，由可信宿主将 `RUN_TICKET` 设为该执行成员在归属范围的有效票据路径。不要沿用起草者票据。启动独立连接。

```sh
test -r "$RUN_TICKET" && MCB_SESSION="$RUN_TICKET" mcbtodo --vault "$ROOT" --scope "$SCOPE" mcp serve --allow-run "$WORK"
```

`--scope` 和工作 UUID 必须显式提供。`--allow-run` 与其他授权开关互斥。远端使用 `MCB_SESSION="$RUN_TICKET" mcbtodo --require-remote --scope "$SCOPE" mcp serve --allow-run "$WORK"`。这些工具不会启动外部 Agent、执行脚本或终止已启动的进程。

### 让受托者逐步汇报

用 `tools/list` 核对只出现下列五个工具。第一次可用这个请求查看工作。每一步都先判断 JSON-RPC 和工具错误，再看 `result.structuredContent`。

```jsonl
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"run_status","arguments":{}}}
```

| 工具 | `arguments` | 处理结果 |
| --- | --- | --- |
| `run_status` | `{}` | 核对 `user`、`session`、`scope`、`item` 和 `base.root`、`base.epoch`。只在 `can_start=true` 时申请开始 |
| `run_start` | `base`、新的 `request_id`、新的 `run` | 收到 `running` 后再开展约定的工作 |
| `run_finish` | 最新 `base`、新的 `request_id`、原 `run`、布尔值 `success`、非空 `result` | 成功进入 `pending_review`，失败为 `failed`。都不会自动完成工作 |
| `run_stop` | 最新 `base`、新的 `request_id`、原 `run`、非空 `reason` | 记录 `stopped`，向人说明卡点、已有证据和下一步所需决定 |
| `run_receipt` | 原 `request_id`、原 `run`、`operation`（`start`、`finish` 或 `stop`） | 核对指定提交的原始结果。不要以当前状态猜测原操作是否成功 |

每次写入前保存完整 `base` 和两个 UUID。一次运行共用一个 `run`，开始、结束或停止各用不同的 `request_id`。不要自行填写身份、目标、执行时间或审批意见。结束或停止前重新调用 `run_status`，确认 `can_finish=true` 且 `run` 正是本次运行。结果和原因各限 8192 个 UTF-8 字节，不能只含空白或包含 NUL 字符。超长内容会被拒绝，请重新拟定摘要并核对原意。只提交获准分享的摘要，不粘贴私人对话或凭据。

- 开始前 `ready=false` 或 `can_start=false` 时，向负责人报告未能开始。让人检查前置、收件箱状态、已有运行和待审记录。没有开始的工作不能用 `run_stop` 制造一条阻塞记录。
- 开始后发现材料缺失，先确认外部动作是否已停，再用 `run_stop` 说明原因。若外部效果不明，明确写出不确定之处，交由人核实。
- 写入后失联或收到 `unknown`，只查 `run_receipt`。核对方法见[应答丢失时怎么核对](#应答丢失时怎么核对)。

### 人复核并接管

1. 用管理身份查 `mcbtodo --vault "$ROOT" --scope "$SCOPE" show "$WORK" --json`，在 `rows[].item.execution.runs` 核对执行者、运行号、摘要和验收材料。
2. 按[指派与实际执行](workspace-root.md#指派与实际执行)决定通过或退回。即使复核通过，字幕是否完成仍需另行决定。没有确认完成前，试放仍会等字幕。
3. 结束委托时记录未决请求号，撤销相应授权、关闭会话。若有紧急风险，立即撤权。失去所需权限、会话或指派后，执行者不能再通过这条连接提交结果或核对回执。由负责人检查留存证据与历史。撤权会保留历史，已经启动的外部进程需要另行处理。

## 应答丢失时怎么核对

**发出写入后无法确认结果，先暂停后续动作。** 保留原请求、身份、根、世代、范围及有关编号。不要重放原写入、换编号再发或替换证明继续提交。核对回执只读取历史，撤回会产生新的写入。

| 刚才做了什么 | 用什么核对 |
| --- | --- |
| 起草或处理计划 | 有计划 `id` 就用 `daily_plan_show` 查状态、选择和逐行内容。还没拿到编号先查 `daily_plan_list`。标题相同不能证明是同一稿 |
| 用 `workspace_submit` 或 CLI `workspace apply` 写入 | 原会话用 `request_id` 查 `workspace receipt`，对照原意和回执。`commit` 是提交编号，若要撤回一次完成，另见[撤回一次完成](first-project.md#撤回一次完成) |
| 用 `run_start`、`run_finish` 或 `run_stop` 写入 | 用原会话、原范围、原工作重新连接，传原 `request_id`、`run` 和 `operation` 给 `run_receipt`。核对 `item`、`run`、`operation`、`request_id`、`commit`、`cursor` 和 `status`。一条开始回执可能仍为 `running`，即使工作后来已经交回。继续前另查 `run_status` |

普通具名会话按原票据查询。用 `WRITE_TICKET` 指向直接写入时的票据，用 `REQUEST_ID` 保存原请求号。本地核对命令是 `MCB_SESSION="$WRITE_TICKET" mcbtodo --vault "$ROOT" --scope "$SCOPE" workspace receipt "$REQUEST_ID"`，远端将 `--vault "$ROOT"` 换成 `--require-remote`。同一用户新签发的票据也不能代查。单项执行的查询还要求成员仍获读写授权且仍受派。查不到、编号不符、权限已失效或外部结果不明时，保留未决状态交给人。不要仅凭最新状态断定旧请求成功或失败。

### 客户端怎样判断成败

1. 按 JSON-RPC `id` 配对应答。检查顶层 `error`。工具不存在、连接未开放该工具或 `arguments` 类型错误时可能收到 `-32602`。这个 `id` 不能用来查写入。
2. 检查 `result.isError`。值为 `true` 时，`result.structuredContent` 包含 `outcome`、`code`、`action`，可附 `reason`、`scope`、`plan_id`、`request_id`、`field` 或从 1 起算的 `row`。`not_sent` 时查输入和连接，`rejected` 时核对拒绝原因，`read_failed` 时保留上次写入状态，`unknown` 按上表核对。
3. 两层都无错误，再验证工具应返回的业务字段。SQLite 成功时保留原始回执。不要靠文本、进程退出码或是否有 `structuredContent` 判断写入成功。处理建议见[错误与核对](error-contract.md)。

## 独立的 Markdown Vault

本节仅适用于[Markdown 日常服务](daily-loop.md#准备默认工作区)。工具目录与 SQLite 分开，`--allow-run`、`--allow-plan-decisions`、`--allow-work-changes` 和 `--allow-scope-notes` 仅适用于 SQLite，`--allow-daily-writes` 仅适用于默认 Markdown Vault。不同存储的委托参数不能合用。

Unix 上的 Markdown 默认库还可通过 `propose_*` 提交待审提案。非 Unix 平台隐藏这些工具，按名称直接调用也会收到 `-32602`。`daily_workbench` 返回 `pending`、`ready`、`timeline` 和 `revisions`。起草时每项取 `revisions[id]`，移动或取消时从 `pending[].previous` 或 `daily_show` 的 `data.blocks[].when` 原样复制 `original`。草稿保存在设备本机。

查某一天的日历可以用 `daily_today` 分页读取工作区时区的议程，或用 `calendar_day` 读取连接所选显示时区的完整一天。在 Linux 默认工作区，两者均查询 Daemon。显式传入默认库路径或它的别名仍然遵守这一约束。连接外部 Markdown Vault 时，`calendar_day` 只读指定目录，日常工具不可用。如果路径改绑导致默认库归属变化，重新连接后再查询。

### Markdown 日常写入

**只在愿意授权直接写入时**，把参数换成 `["mcp", "serve", "--allow-daily-writes"]` 并重连。这个连接可以逐项改工作，工具没有逐次确认弹窗，完成还可能触发工作流。需要先问人的步骤由调用方执行。现有提案仍按原要求审核，计划工具仍不能批准或撤回。

连接参数控制该 MCP 服务暴露的操作，工具请求本身无法开通权限。它不会授权运行新脚本、批准脚本发布或管理用户。Agent 如果还能直接运行命令或改文件，那些能力需另行管理。

1. `daily_review` 查跨日原因，`daily_why` 看阻塞，`daily_next` 和 `daily_today` 对照可做项和日程。分页默认 25 条，最多 100 条。继续时用上页 `next_offset` 作 `offset`，带上同一 `version` 和原日期。
2. `daily_show` 的 `target` 接受 UUID 或唯一标题。已有工作写入时把 `data.item.id`、`data.revision` 作为 `id`、`expected_revision`。分页版本不能替代文档修订。转入笔记用 `list_inbox` 中的 UUID 和修订。
3. `daily_preview_schedule` 再加 `start` 和 `end`，移动还要传 `original`。预览不会占位。授权连接用相同输入调用 `daily_schedule` 或 `daily_move`。重叠只提醒，提交时重新计算。
4. 用 `daily_done` 的 `unlocked` 报告本次解锁。反悔时先看 `daily_preview_undo` 的 `undo.field` 和目标值，再把 `undo.proof` 作为 `daily_undo` 的 `proof`。单项撤回仅能恢复最近一次符合条件的操作。

Markdown 修改成功时，回执给出 `outcome=confirmed`、`action=refresh` 或 `none`，可能附 `projection_warning`。已经保存但刷新失败时只处理刷新。修订过期要重读、说明差异，再请用户确认。未收到应答时保留原意，核对记录，避免重复创建工作、捕获笔记或新增时段。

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
cargo test --locked -p mcbtodo --test mcp_authority
cargo xtask smoke mcp
cargo xtask smoke mcp --codex /usr/bin/codex
cargo run --release --locked -p mcbtodo-xtask -- bench workspace-board --mcp --samples 20
```

[单根演练](../xtask/src/journeys/mcp/workspace.rs)检查多会话授权、范围选择、并发改名、过期证明、部分采纳、直接提交与重试、按游标更新、跨日、重启、撤回和同路径换库。随后验证独立的 [Markdown 日常服务](../xtask/src/journeys/mcp.rs)和[计划演练](../xtask/src/journeys/plan.rs)。

带 `--codex` 的命令为可选步骤，Rust 驱动在临时 CODEX_HOME 通过 [app-server](https://developers.openai.com/codex/app-server) 验证工具发现及调用，包括读取另一 MCP 客户端创建的 SQLite 草稿。没有模型回合。临时环境可能提示无法创建辅助程序别名。

最后一条对比 256 项工作中 CLI 每次只修改一个标题后的完整与增量工作台。每轮交替两种请求的先后，核对同一游标及行内容。时间从发送工具调用到客户端核对调用结果，包含 stdio 和 Daemon 往返，不含进程启动及业务写入。字节只计 `structuredContent` 的紧凑 JSON。使用 release 构建测试驱动，减少驱动自身解析开销。

支持 [2026-07-28 每请求元数据](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle)及 [2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)、[2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle) 的初始化握手。现代协议的服务发现和工具列表按[发现结果定义](https://modelcontextprotocol.io/specification/2026-07-28/schema#discoverresult)返回私有缓存范围与零缓存时间，以区分不同连接的授权。协议协商不改变授权范围。
