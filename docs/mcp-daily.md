# 让 Agent 拟定日程

希望自己决定最后采用哪几项时，使用默认 MCP 连接。Agent 能看工作、试排和保存共享草稿，也能通过 `propose_*` 提交待审提案。修改已有计划、批准和撤回都需要在人的客户端操作。

## 连接默认工作区

日常工具需要 Linux 和同一账户的[默认工作区及 Daemon](daily-loop.md#准备默认工作区)。在支持 stdio 的 MCP 客户端中指定 `mcb` 的绝对路径和两个参数。以 [Codex 配置](https://developers.openai.com/codex/mcp)为例，用 `command -v mcb` 的输出替换路径。

```toml
[mcp_servers.mcbtodo]
command = "/absolute/path/to/mcb"
args = ["mcp", "serve"]
```

连接后先让 Agent 查今天的工作台。服务离线时，先启动 `mcbtodo-daemon`。日常工具不会改为直接编辑 Markdown。

## 共同安排一天

> 先处理昨天留下的、阻塞发送报告的前置。保留原截止日，试排今天上午，告诉我哪些时间冲突。只起草，等我在工作台采纳。

1. `daily_workbench` 返回 `pending`、`ready`、`timeline` 和 `revisions`。可传 `date`，默认取工作区今天。同一工作可能跨栏出现，用 UUID 匹配修订。
2. `daily_plan_draft` 接受 `{"edits":[…]}`。每行填 `action`、工作 `id` 和取自 `revisions[id]` 的 `expected_revision`，一次 1 至 24 行。把计划编号、差异、冲突和阻止提交的原因交给用户。草稿只保存在本机计划状态中。
3. 用户在[工作台或命令行](day-plans.md#先审阅后发布)调整、采纳和撤回。Agent 用 `daily_plan_list` 和 `daily_plan_show` 核实状态。没有收到起草回执时先查列表。已有草稿被人改过时，新的建议另存一份。

`daily_plan_show` 接受计划 `id`。状态为 `draft`、`applied` 或 `undone`。JSON 保留正向差异，`selected` 标记采纳行。下表也适用于 `mcb plan draft --stdin` 的数组元素。CLI 直接传数组，允许用 `target` 指定唯一标题或 UUID，省略 `expected_revision` 时以起草时的文档为准。

| action | 每行额外字段 |
| --- | --- |
| `schedule` | `start`、`end` |
| `move` | `start`、`end`、`original` |
| `unschedule` | `original` |
| `due` | `date` |
| `clear_due` | 无 |
| `edit` | `title` |
| `depend`、`undepend` | `prerequisite` 填前置工作 UUID |

`original` 从工作台的 `pending[].previous` 或 `daily_show` 的 `data.blocks[].when` 原样复制，保留完整起止时间及原时区。未注明偏移的时间按工作区时区解释。

<a id="在-cli-调整草稿"></a>

命令行示例见[在 CLI 重放三行草稿](day-plans.md#在-cli-重放三行草稿)。

## 单项委托

**只在愿意授权直接写入时**，把参数换成 `["mcp", "serve", "--allow-daily-writes"]` 并重连。这个连接可以逐项改工作，工具没有逐次确认弹窗，完成还可能触发工作流。需要先问人的步骤由调用方执行。现有提案仍按原要求审核，计划工具仍不能批准或撤回。

连接参数控制该 MCP 服务暴露的操作，工具请求本身无法开通权限。它不会授权运行新脚本、批准脚本发布或管理用户。Agent 如果还能直接运行命令或改文件，那些能力需另行管理。

1. `daily_review` 查跨日原因，`daily_why` 看阻塞，`daily_next` 和 `daily_today` 对照可做项和日程。分页默认 25 条，最多 100 条。继续时用上页 `next_offset` 作 `offset`，带上同一 `version` 和原日期。
2. `daily_show` 的 `target` 接受 UUID 或唯一标题。已有工作写入时把 `data.item.id`、`data.revision` 作为 `id`、`expected_revision`。分页版本不能替代文档修订。转入笔记用 `list_inbox` 中的 UUID 和修订。
3. `daily_preview_schedule` 再加 `start` 和 `end`，移动还要传 `original`。预览不会占位。授权连接用相同输入调用 `daily_schedule` 或 `daily_move`。重叠只提醒，提交时重新计算。
4. 用 `daily_done` 的 `unlocked` 报告本次解锁。反悔时先看 `daily_preview_undo` 的 `undo.field` 和目标值，再把 `undo.proof` 作为 `daily_undo` 的 `proof`。单项撤回仅能恢复最近一次符合条件的操作。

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

在源码根目录，用同版本的 `mcb` 和 `mcbtodo-daemon` 所在目录运行。两次演练共用[隔离工作区](../scripts/mcp-session.mjs)。

```sh
bin=$(dirname "$(command -v mcb)")
bun scripts/mcp-daily.mjs "$bin"
bun scripts/mcp-plan.mjs "$bin"
```

[日常演练](../scripts/mcp-daily.mjs)检查授权、跨日分页、依赖环、外部编辑、并发改期、重启、撤回、解锁和重开。[计划演练](../scripts/mcp-plan.mjs)覆盖两客户端竞争、过期确认、部分采纳、整批撤回和拒绝覆盖。另生成 160 项工作，对照 CLI 与 MCP 超过 64 KiB 的多帧工作台。

可在命令末尾追加 Codex 可执行文件路径。此时脚本在临时 CODEX_HOME 通过 [app-server](https://developers.openai.com/codex/app-server) 验证工具发现及调用，没有模型回合。临时环境可能提示无法创建辅助程序别名。

支持 [2026-07-28 每请求元数据](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle)及 [2025-11-25](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)、[2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/basic/lifecycle) 的初始化握手。现代协议的服务发现和工具列表按[发现结果定义](https://modelcontextprotocol.io/specification/2026-07-28/schema#discoverresult)返回私有缓存范围与零缓存时间，以区分不同连接的授权。协议协商不改变授权范围。
