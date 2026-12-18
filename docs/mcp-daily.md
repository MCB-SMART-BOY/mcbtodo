# 让 Agent 协助安排下一天

人和 Agent 使用同一个本地 Daemon。新工作区先执行 `mcb init`，在同一账户启动 `mcbtodo-daemon`。配置支持 MCP 标准输入输出的客户端，命令填写本次构建的 `mcb` 的绝对路径，参数填写 `mcp` 和 `serve`。下列为 [Codex 配置格式](https://developers.openai.com/codex/mcp)的示例。

```toml
[mcp_servers.mcbtodo]
command = "/absolute/path/to/mcb"
args = ["mcp", "serve"]
```

默认允许读取、试排、预览撤回、保存共享计划草稿和使用原有 `propose_*` 工具提交提案。日常业务工具仅在 Linux 默认 Vault 可用。服务离线时先启动 Daemon，工具不会改成直接编辑 Markdown。

**显式委托**。仅对可信的本机 Agent，把参数改为 `["mcp", "serve", "--allow-daily-writes"]` 并重启连接。该连接可在默认工作区直接完成、编辑和重排日常工作，无需逐次通过提案队列。完成操作可能触发已配置的工作流。该开关不授予脚本发布审批、运行新脚本或管理用户的能力。未启用时，直接写入工具不在列表中，按名称调用也会被拒绝。请求参数不能开启权限。已有提案工具保持原有审核要求。此开关只控制 MCP 服务暴露的操作，不能限制本来就有本机文件或命令行访问权限的程序。

## 共同安排一天

想让人看过整份计划再决定时，用默认连接。可以这样委托。

> 帮我安排今天。优先处理昨天留下、会阻塞发送报告的前置。保留原截止日，先做一份共享草稿。告诉我移动了哪些时段、有哪些冲突，等我在工作台采纳。

1. Agent 用 `daily_workbench` 一次读取 `pending`、`ready` 和 `timeline`。可传 `date`，默认取工作区今天。用 `revisions[工作 UUID]` 取对应修订。同一工作可能同时出现在待处理和可执行区域。查询完整分页列表时仍用 `daily_review`、`daily_next` 和 `daily_today`。
2. 用 `daily_plan_draft` 传入 `{"edits":[…]}`，一次保存 1 至 24 行。每行需要 `action`、工作 `id` 和 `expected_revision`。保存只写本机计划状态，工作文档保持原样。将返回的计划 UUID、差异、冲突和阻止提交的问题交给用户。
3. 用户通过 `mcb plan list`、`mcb plan show 计划UUID`、终端工作台或桌面工作台查看同一份草稿，调整时段、勾选部分行，再决定提交或放弃。改动一行会改变预览凭据，请重新阅读整组影响。已提交计划可整批撤回。
4. Agent 用 `daily_plan_list` 查近期计划，用 `daily_plan_show` 传计划 `id` 查看内容和状态。状态为 `draft`、`applied` 或 `undone`。JSON 保留最初的正向差异，`selected` 标识采纳的行。未收到起草回执时先查列表，避免重复起草。用户已经调整草稿后，另一个建议应另存一份。

| action | 每行额外字段 |
| --- | --- |
| `schedule` | `start`、`end` |
| `move` | `start`、`end`、`original` |
| `unschedule` | `original` |
| `due` | `date` |
| `clear_due` | 无 |
| `edit` | `title` |
| `depend`、`undepend` | `prerequisite` 填前置工作 UUID |

`original` 从工作台的 `pending[].previous` 或 `daily_show` 的 `data.blocks[].when` 原样复制。排期字段的输入规则与单项试排相同。整批提交前重新核对目标和预览。发生冲突时先读最新结果，无法直接采用的行可以取消勾选，重新检查剩余行。

计划工具不开放修改已有草稿、批准或撤回的接口。`--allow-daily-writes` 仍可逐项修改工作。如果需要强制人工确认，请使用默认连接并控制 Agent 在 MCP 之外的文件和命令访问权限。

## 在 CLI 调整草稿

以下命令基于已经存在的三项工作。每次执行提交或撤回命令前，请先检查上一条命令显示的内容。按示例替换计划 UUID 和凭据。

```sh
mcb workbench --date 2026-12-19
mcb plan draft --schedule 整理评审结论 2026-12-19T09:00 10:00 \
    --schedule 核对记录 2026-12-19T09:30 10:30 --due 发送报告 2026-12-21
mcb plan list
mcb plan show "$id"
mcb plan revise "$id" --proof "$draft" --only 1,2 --time 2 2026-12-19T10:00 11:00
mcb plan apply "$id" --proof "$revised"
mcb plan show "$id"
mcb plan undo "$id" --proof "$undo_preview"
```

`--only` 从 1 编号。多次指定 `--time` 能在一次调整中改变多行。CLI 也可以用 `mcb plan draft --stdin` 读取 JSON 数组，行字段同上。用户可以用 `target` 填唯一标题或 UUID，省略 `expected_revision` 时按起草时的文档绑定。要替换整个草稿，用 `mcb plan revise "$id" --proof "$draft" --stdin`，默认全选新行。手工核对后传入 `--proof`，建议脚本先读取 `mcb plan show "$id" --json` 保存同一份预览中的 `proof`。自动重读并提交最新凭据会绕开用户实际看过的版本。

## 单项委托

> 查昨天没做完和已过期的工作，优先列出可做的前置。帮我试排今天上午，先说冲突和会移动哪一块。等我确认后再调整，保留截止。完成由我确认。报告本次实际解锁的工作。

1. 用 `daily_review` 读取工作区日期，也可传 `{"date":"2026-12-19"}` 重放。每项只返回一次，`overdue`、`yesterday`、`unscheduled` 可以同时为真。用 `daily_why` 查阻塞，`daily_next` 查当前可做项，`daily_today` 对照日程。
2. 用 `daily_show` 传 `target` 查 UUID 或唯一标题。已有对象写入要求 `id` 与 `expected_revision`，分别从 `data.item.id`、`data.revision` 获取。收件箱转入用 `list_inbox` 的条目 UUID 和修订。新建工作与捕获笔记没有既有目标。
3. `daily_preview_schedule` 传入这两个字段，另加 `start`、`end`。移动已有块时还须传 `original`，直接复制 `daily_review` 中的 `previous` 或 `daily_show` 中的 `blocks[].when`，含完整起止时间及原时区。未注明偏移的时间按工作区时区解释。预览不预留时段。若用户要求先确认，应用或 Agent 必须等待确认。写入工具没有额外确认弹窗。
4. 已授权时，同一输入用 `daily_move` 移动或 `daily_schedule` 新增。冲突只提醒，确认会再次计算并返回冲突。需要撤回时先用 `daily_preview_undo` 核对 `undo.field` 和目标值，提交 `daily_undo` 时必须传入 `proof`，取自刚才的 `undo.proof`。撤回只针对所选对象当前可撤回的一次变更。
5. 工具返回 `isError` 时停止依赖该结果的后续操作。过期时重读、解释差异并重新确认。回执丢失时先核对实际状态，尤其不要自动重试创建工作、捕获笔记和新增时段。人更新工作后，Agent 的旧计划即使标题未变也可能失效。处理完成后以 `daily_done` 回执中的 `unlocked` 报告本次解锁。

| 可用范围 | 工具 |
| --- | --- |
| 默认查询 | `daily_review`、`daily_today`、`daily_next`、`daily_show`、`daily_why` |
| 默认工作台与计划 | `daily_workbench`、`daily_plan_list`、`daily_plan_show`、`daily_plan_draft` |
| 默认预览 | `daily_preview_schedule`、`daily_preview_undo` |
| 显式委托后可直接创建、整理、改名 | `daily_capture`、`daily_file`、`daily_add`、`daily_edit` |
| 显式委托后可直接安排 | `daily_due`、`daily_clear_due`、`daily_schedule`、`daily_move`、`daily_unschedule` |
| 显式委托后可直接调整关系与状态 | `daily_depend`、`daily_undepend`、`daily_done`、`daily_reopen`、`daily_undo` |

分页查询默认每页 25 条，最多 100 条。下一页传 `offset` 等于前一页的 `next_offset`，同时传前一页 `version`。日期查询还要重复原日期，避免跨午夜换日。页面的 `version` 用于查询观察一致性，`expected_revision` 来自目标文档的修订。

## 复测

```sh
cargo build --locked -p mcbtodo --bin mcb -p mcbtodo-daemon --bin mcbtodo-daemon
bun scripts/mcp-daily.mjs "${CARGO_TARGET_DIR:-$PWD/target}/debug"
# 可选，指定本机的 Codex 可执行文件
bun scripts/mcp-daily.mjs "${CARGO_TARGET_DIR:-$PWD/target}/debug" /usr/bin/codex
bun scripts/mcp-plan.mjs "${CARGO_TARGET_DIR:-$PWD/target}/debug" /usr/bin/codex
```

[共享计划演练](../scripts/mcp-plan.mjs)也可省略 Codex 路径。传入时脚本通过 Codex app-server 的默认连接起草，用户步骤由 CLI 执行。演练检查两客户端同时调整、过期确认、冲突消解、部分采纳、重启、整批撤回以及外部编辑后拒绝覆盖。另生成 160 项工作，逐项对照 CLI 和 MCP 的工作台结果，覆盖超过 64 KiB 的多帧响应。两条演练共用[隔离工作区和连接管理](../scripts/mcp-session.mjs)。

[复测脚本](../scripts/mcp-daily.mjs)创建临时 HOME，启动独立 Daemon 和真实 stdio 进程。它检查默认拒绝直接写入、跨日分页、依赖成环被拒、外部手改 Markdown、CLI 并发改期、服务重启、撤回核对、完成解锁与重开阻塞。可选探测另建临时 CODEX_HOME，启动 Codex app-server 临时线程，通过 [MCP 发现和调用接口](https://developers.openai.com/codex/app-server)验证默认连接可读取、授权连接可新建，并从 CLI 核对。没有发起模型回合，不需要编辑个人配置。临时环境下 Codex 可能提示无法建立辅助程序别名。

支持 [2026-07-28 每请求元数据](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle)及 [2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)、[2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle) 的初始化握手。现代协议的服务发现和工具列表按[发现结果定义](https://modelcontextprotocol.io/specification/2026-07-28/schema#discoverresult)返回私有缓存范围与零缓存时间，以区分不同连接的授权。协议协商不改变授权范围。
