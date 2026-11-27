# WorkItem 查询契约

`query` 对原生 v2 WorkItem、v1 Task 和 v1 WorkUnit 使用同一套筛选、排序和分组。周期发生项在 Vault 中已有独立文档时按独立 UUID 参与。每行返回 UUID、来源、标题、有效 Project、直接父项、状态、readiness、revision、优先级、标签、估时、截止和计划开始时间。Project、Inbox、日历事件和时间块继续由原有视图读取。

## 自定义查询

下面的请求选择就绪且截至当天有截止日期的工作，取按截止排序的前 20 条，再按 Project 分组。

```json
{"version":1,"filter":{"op":"and","args":[{"op":"readiness","value":"ready"},{"op":"due","test":{"op":"through","value":"today"}}]},"sort":[{"by":"due","direction":"asc"}],"group_by":"project","limit":20}
```

- CLI 使用 `mcbtodo query --query-json '<JSON>' --json`。可用 `--preset today` 替换 JSON 参数。用全局 `--vault` 和 `--timezone` 选择本地来源和时区，或用 `query --daemon` 从 Linux 默认 Vault 读取。
- TUI 使用 `:work-query json <JSON>` 或 `:work-query today`。在 `work-query` 后加 `at <RFC3339>` 可固定时钟。使用实际时钟的面板每分钟重读，也在 Vault 刷新时重读。
- 只读 MCP 工具 `query_work_items` 接受 `preset` 或 `query_json` 字符串，两者只能传一个。可同时传 `as_of`。工具沿用 MCP 启动时选定的 Vault 和时区。

| `filter.op` | 参数与含义 |
| --- | --- |
| `all`, `and`, `or`, `not` | `all` 无参数。`and`、`or` 使用 `args` 数组。`not` 使用单个 `arg`。 |
| `status` | `value` 为 `todo`、`in_progress`、`waiting_review`、`completed`、`cancelled` 或 `archived`。 |
| `state` | `value` 为 `open`、`user_waiting`、`done` 或 `archived`。`open` 包含待做、进行中及等待审核。`user_waiting` 对应等待审核的状态。 |
| `readiness` | `value` 为 `ready`、`blocked` 或 `not_applicable`。仅已完成的前置满足依赖。 |
| `project`, `parent` | `test` 为 `{"op":"is","value":"UUID"}` 或 `{"op":"unset"}`。`project` 使用继承后的归属。`parent` 使用直接父项。不存在的 UUID 返回零匹配。 |
| `tag` | `value` 为精确且区分大小写的标签。 |
| `priority` | `cmp` 为 `eq` 或 `ge`，`value` 为 `low`、`normal`、`high` 或 `urgent`。 |
| `estimate_minutes`, `estimate_unset` | 分钟比较用 `cmp`（`le`、`lt`、`ge`、`eq`）与无符号整型 `value`。`estimate_unset` 无参数。 |
| `due`, `scheduled` | `test` 支持 `on`、`before`、`through`（带 `value`），`between_inclusive`（带 `from`、`through`），以及 `set`、`unset`。`due` 另支持 `before_now`，`scheduled` 另支持 `after_now`。 |

日期参数接受 `YYYY-MM-DD` 或 `today`。范围包含两端，最多 366 日。`today` 按请求的 IANA 时区将一次采集的当前时刻或显式 RFC 3339 时刻换算成日期。纯日期保持原值，定时字段按原瞬间换算。日期截止在 `date < today` 时逾期，定时截止在 `instant < as_of` 时逾期。计划使用原生 `planned_time.start`，在 `start > as_of` 时仍属未来。旧活动期和预留时间块继续用于原有日历语义。

缺截止、计划或估时时，对它作日期或数值比较返回假。`unset` 匹配缺失值，`not` 对整个谓词取反。例如 `not(due(on(today)))` 包含无截止的项。除有效 Project 外，筛选使用行自身的字段。缺失的输出字段为 `null`，空集合为 `[]`。

## 排序、分组和上限

省略筛选时匹配全部，省略排序时按 UUID 字节升序。排序支持 `due`、`scheduled`、`priority`、`estimate`、`title`，每条规则带 `asc` 或 `desc`。缺值始终在末尾，平局始终按 UUID 升序。标题按 UTF-8 字节排序。截止和计划先比较所选时区的日历日。同日定时值按原瞬间比较，升序时纯日期在当日所有定时值之后。

全局排序之后取 `limit`，然后才按 `project`、`status` 或 `priority` 做单层分组。Project 按 UUID 排序，未归属最后。状态按待做、进行中、等待审核、完成、取消、归档排列。优先级组从低到高。同组保留原相对顺序。省略 `group_by` 时，非空结果为一个 `key: null` 的平面组，零匹配时 `groups` 为空。

请求上限为 8 KiB UTF-8 JSON、8 层、64 个筛选节点、每个组合 1–16 项、标签 128 字节、最多 3 个不同排序键。`limit` 默认为 50，范围 1–200。版本、未知字段、重复键、显式 `null`、类型错配和超限输入会报错。`has_more` 表示结果还有匹配项，可缩小筛选范围。紧凑 JSON 页最多 32 KiB，超过时整次返回 `result_too_large`。可以降低 `limit` 或通过现有按 UUID 的详细读取查看单个项。

## 后续分期

1. Saved Views 从可选的 TOML 配置读取同一个版本化 AST，供 CLI 和 TUI 共用。
2. 直接编辑使用类型化补丁和预期 revision，保持未编辑字段和 Markdown。批量操作另用经审阅的 UUID/revision 集合，预检冲突后逐项报告提交结果、失败和未尝试项。
3. 移动校验目标、循环和后代的有效项目归属。恢复分别处理重新打开、撤销取消与软删除恢复，保留 UUID 并检查目标和关系冲突。
4. 共享搜索先实现有界标题和标签筛选，再加正文索引、稳定排名和访问边界。现有文档 picker 仍供快速打开源文件。
