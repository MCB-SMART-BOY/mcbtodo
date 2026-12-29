# 跨类型查找、编辑和整理工作

在 **Markdown 文件库**中，想把原生 WorkItem、Task 和 WorkUnit 放在一张清单里，用 `mcbtodo query`。已有独立文档的周期发生项按各自的 UUID 返回。项目、收件箱、日历事件和时间块用各自的视图查看。要找实际日历空档，用[今日工作台](day-plans.md)。

大纲、按 UUID 查询与筛选共用[同一份字段映射](../crates/vault/src/work_item_projection.rs)。`source` 表示实际的文档类型，`readiness` 表示当前就绪情况。`depth` 只决定展示层级。查询不会转换文档，转换前须单独预览并复核。

## 先用内建清单

下面从空库走一遍搜索、单项编辑、批量预览和确认。需要 Linux、Bash、jq 和 0.12.3 核心。先按[准备默认工作区](daily-loop.md#准备默认工作区)另建练习文件库，运行 `notes_cli init`，让 `notes_cli serve` 在第一个窗口保持运行。第二个窗口按同页恢复 `notes_home` 和两个函数，跳过建库，核对 `notes_cli doctor --json` 里的库路径。**各段都用 `notes_cli`**。直接改用 `mcbtodo` 可能会访问日常库。

以下两个命令在空库中还查不到工作。第二个命令的 JSON 中没有过期的工作行。

```sh
notes_cli query --preset next
notes_cli query --preset overdue --as-of 2026-12-19T09:00:00+08:00 --json
```

| 预设 | 选哪些工作 |
| --- | --- |
| `today` | 今天截止或原生计划今天开始的未结束工作 |
| `overdue` | 已过截止的未结束工作。纯日期比本地日期，精确截止比时刻 |
| `next` | 已就绪、无需等审核、计划尚未设置或已经开始的未结束工作。先按优先级，再按截止 |
| `waiting` | 受阻或等待审核的未结束工作 |
| `completed` | 已完成，按标题排列 |

`--as-of` 固定判断日期和逾期的时钟，仍读取当前文件。默认本地读取，可用 `--vault`、`--timezone` 指定库和时区，`--daemon` 读取 Linux 默认服务。日常 `mcbtodo today` 包含时间块，和上面的 `today` 选择范围不同。

## 文字搜索

下面会写入两项带同一标签的工作。先在第二个窗口为查询和预览文件建一个空目录。若创建失败，先停下。后续请留在该目录，部分命令需要将这里的绝对路径传给在练习库运行的程序。

```sh
pages=$(mktemp -d /tmp/tmp.XXXXXXXXXX) && cd "$pages" && pwd
```

应看到新目录路径。若创建工作的响应不明，先按下面的标签查询，核对标题和 UUID，不要重建同一项。

```sh
notes_cli vault create-work-item --title 整理记录 --tag 评审
notes_cli vault create-work-item --title 校对附录 --tag 评审
notes_cli query --search 评审 --json > page.json
jq '.groups[].rows[] | {id, title, source, revision}' page.json
```

`--search` 匹配标题或单个标签中的连续文字，覆盖所有状态，按标题和 UUID 返回前 50 项。输入去首尾空白前最多 128 个 UTF-8 字节，不允许控制字符或空白结果。逐字符转 Unicode 小写后按字面比较，内部空格、标点和组合字符编码有意义。

终端输入 `:work-search 评审`，结果中按 `/` 再搜。`:search` 另用于查找源文档。MCP 用 `query_work_items` 的 `query_json` 字符串传入 `text` 筛选。

## 编辑单个 WorkItem

从刚才的结果中取“整理记录”的 UUID 和修订，改成“整理决议”。执行后返回 UUID 和新修订。若看到 `Revision changed`，先重新查询、核对当前内容和修订，别重放原补丁。

```sh
id=$(jq -er '.groups[].rows[] | select(.title == "整理记录") | .id' page.json)
rev=$(jq -er '.groups[].rows[] | select(.title == "整理记录") | .revision' page.json)
notes_cli vault patch-work-item --id "$id" --revision "$rev" \
    --patch-json '{"title":"整理决议","priority":"urgent"}'
```

终端中选中结果行，Enter 打开表单。Tab 和 Shift+Tab 切字段，Delete 清空，Enter 保存，Esc 放弃。标签写 JSON 字符串数组，`[]` 清空。估时填正整数分钟。截止可填日期或带偏移的 RFC 3339。定时计划要填带偏移的起止时间，偏移须符合 Vault 时区。清空字段可清除估时或截止，清空两端可移除计划。

| 来源 | 可编辑字段 |
| --- | --- |
| Task | 标题、优先级、标签、截止 |
| WorkUnit | 标题、优先级、标签、截止、估时 |
| WorkItem | 标题、优先级、标签、截止、估时、定时计划 |

`estimate`、`deadline`、`plan` 使用 `{"operation":"set","value":…}` 或 `{"operation":"clear"}`。`estimate` 的值为正整数，`deadline` 沿用查询行的日期或带时区时刻结构，`plan` 的值为 `{"start":"RFC3339","end":"RFC3339"}`。省略字段表示沿用当前值。身份、归属和关系字段超出补丁范围。CLI 拒绝未知字段、不支持的字段和过期 revision，整笔补丁由一次写入发布。若被编辑的日期或计划映射含有额外 YAML 字段，应用会拒绝替换以保留原数据。

已归档项只读。终端在冲突时保留草稿，先核对差异，Esc 返回后重新打开新版本。Linux 默认库编辑需要 Daemon，外部库用本地应用写入。

## 批量操作、结构移动与恢复

重新查询，检查两行标题后生成预览。这次把两项都设为 `high`，其中“整理决议”会从 `urgent` 下调。

```sh
notes_cli query --search 评审 --json > current.json
jq '.groups[].rows[] | {id, title, priority}' current.json
first=$(jq -er '.groups[0].rows[0].id' current.json)
second=$(jq -er '.groups[0].rows[1].id' current.json)
notes_cli vault work-item batch-preview --query-page "$PWD/current.json" \
    --select "$first" --select "$second" \
    --change-json '{"operation":"patch","patch":{"priority":"high"}}' > preview.json
jq .review preview.json
```

核对 UUID、属性、父项、项目和受影响的后代。预览未锁定文件。决定修改才运行确认，再重查结果。

```sh
notes_cli vault work-item batch-confirm --preview "$PWD/preview.json"
notes_cli query --search 评审
```

- 一次选 1 至 16 项，`--query-page` 可重复，最多 16 页。重复 UUID 的修订或归属不一致时拒绝。`--change-json` 最多 4 KiB，支持 `patch`、`status` 和 `move`，后两种只适用于原生 WorkItem。
- 终端用空格标记，换筛选后隐藏项仍保留原修订。看 `marked` 和 `hidden` 计数，按 c 或 `:work-batch clear` 清空。输入 `:work-batch patch JSON`、`:work-batch status STATUS`、`:work-batch restore` 或 `:work-batch move independent|project UUID|parent UUID`。审阅包含隐藏项，Enter 确认，Esc 取消。
- 结构移动的目标为 `{"kind":"independent"}`、`{"kind":"project","id":"UUID"}` 或 `{"kind":"parent","id":"UUID"}`。禁止自指、循环、把项目当父项，或让后代明示的项目与新归属冲突。只改被移动项，继承归属的后代原文保持不变。
- 恢复将完成或取消的项改回 `todo`，保留 UUID、依赖、层级、流程修订、证据和正文。归档项不能恢复，依赖未满足时不能完成。

**确认时先在写锁内检查全部目标。** 修改、移动、删除、身份变化、跨库重放或预览被篡改都会触发核对。预检拒绝（`rejected`）时没有写入。通过后逐项替换文件，首次失败或目录同步未确认后停止，前面成功的项会保留。这里与[整批发布的日程计划](day-plans.md)处理方式不同。

| 逐项回执 | 下一步 |
| --- | --- |
| `published`、`unchanged` | 已发布或原文无需修改 |
| `published_unconfirmed` | 文件已替换，目录同步未确认。先核对实际内容 |
| `failed`、`skipped` | 失败或未执行。刷新查询后，只为仍要改的项重新预览 |

## Saved Views

把查法保存为命名视图，每次打开都从当前 Vault 取结果。示例的两项工作都未设截止时间，查询应为空。用 `notes_cli saved-view list` 检查定义是否已保存。

```sh
notes_cli saved-view create due-review --name 过期工作 --preset overdue
notes_cli query --view due-review --as-of 2026-12-19T09:00:00+08:00 --json
```

下表列出完整命令名，在练习库仍用 `notes_cli` 代替开头的 `mcbtodo`，终端界面用 `notes_cli tui`。结束练习时在服务窗口按 Ctrl+C。CLI 和 TUI 共享 `~/.config/mcbtodo/saved-views.toml`。上面的五个内建 ID 只读。自定义 ID 以小写 ASCII 字母开头，后续可用小写字母、数字或连字符，末尾不能为连字符，共 1 至 48 字符。显示名允许重复，限 1 至 96 个 UTF-8 字节，无首尾空白和控制字符。最多保存 64 个定义。

| 操作 | CLI | TUI |
| --- | --- | --- |
| 列出 | `mcbtodo saved-view list` | `:saved-view`，用 `↑` / `↓` 定位并按 `Enter` 打开 |
| 打开 | `mcbtodo query --view ID --json` | `:saved-view open ID` |
| 创建 | `mcbtodo saved-view create ID --name NAME --query-json 'JSON'`，也可用 `--preset ID` 选择预设 | `:saved-view create ID NAME \| JSON` |
| 保存当前查询 | 用相同的 JSON 或预设创建 | `:saved-view save ID NAME` |
| 修改 | `mcbtodo saved-view update ID --name NAME` 或 `--query-json 'JSON'`，两者可合用 | 打开定义后用 `:saved-view update NAME`、`:saved-view update \| JSON` 或 `:saved-view update NAME \| JSON` |
| 移除 | `mcbtodo saved-view remove ID` | 打开定义后用 `:saved-view remove` |

终端用 `:saved-view open ID RFC3339` 固定时钟。创建、保存或修改后使用实时时钟。r 重新查数据，按 ID 重开还会重读定义。配置出错时仍可用内建项。遇到并发修改，先重开再编辑。保存可能重排 TOML 并移除注释，详见[存储与同步](storage-and-sync.md#saved-views-configuration)。

<details>
<summary>手写配置示例 · 另建一个按项目分组的清单</summary>

```toml
version = 1

[views.due-through-today]
name = "截至今天"
layout = "list"
query_json = '{"version":1,"filter":{"op":"due","test":{"op":"through","value":"today"}},"sort":[{"by":"due","direction":"asc"}],"group_by":"project"}'
```

已有文件只追加对应表。布局仅支持 `list`。无 `group_by` 时显示平面列表，指定后显示单层分组。未知字段、重复 ID、不支持的版本或布局和无效查询会被拒绝。

</details>

## 自定义查询

以下先按截止排序，取截至今天就绪的前 20 条，再按项目分组。CLI 将 JSON 作为字符串交给 `mcbtodo query --query-json '…' --json`。

```json
{"version":1,"filter":{"op":"and","args":[{"op":"readiness","value":"ready"},{"op":"due","test":{"op":"through","value":"today"}}]},"sort":[{"by":"due","direction":"asc"}],"group_by":"project","limit":20}
```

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
| `text` | `value` 为标题或单个标签中的字面子串，匹配规则见下文。 |
| `priority` | `cmp` 为 `eq` 或 `ge`，`value` 为 `low`、`normal`、`high` 或 `urgent`。 |
| `estimate_minutes`, `estimate_unset` | 分钟比较用 `cmp`（`le`、`lt`、`ge`、`eq`）与无符号整型 `value`。`estimate_unset` 无参数。 |
| `due`, `scheduled` | `test` 支持 `on`、`before`、`through`（带 `value`），`between_inclusive`（带 `from`、`through`），以及 `set`、`unset`。`due` 另支持 `before_now`，`scheduled` 另支持 `after_now`。 |

日期参数接受 `YYYY-MM-DD` 或 `today`。范围包含两端，最多 366 日。`today` 按请求的 IANA 时区将一次采集的当前时刻或显式 RFC 3339 时刻换算成日期。纯日期保持原值，定时字段按原瞬间换算。日期截止在 `date < today` 时逾期，定时截止在 `instant < as_of` 时逾期。计划使用原生 `planned_time.start`，在 `start > as_of` 时仍属未来。旧活动期和预留时间块继续用于原有日历语义。

缺截止、计划或估时时，对它作日期或数值比较返回假。`unset` 匹配缺失值，`not` 对整个谓词取反。例如 `not(due(on(today)))` 包含无截止的项。除有效 Project 外，筛选使用行自身的字段。没有定时计划时省略新增的 `planned_end` 字段。其他缺失的输出值为 `null`，空集合为 `[]`。

## 排序、分组和上限

省略筛选时匹配全部，省略排序时按 UUID 字节升序。排序支持 `due`、`scheduled`、`priority`、`estimate`、`title`，每条规则带 `asc` 或 `desc`。缺值始终在末尾，平局始终按 UUID 升序。标题按 UTF-8 字节排序。截止和计划先比较所选时区的日历日。同日定时值按原瞬间比较，升序时纯日期在当日所有定时值之后。

全局排序之后取 `limit`，然后才按 `project`、`status` 或 `priority` 做单层分组。Project 按 UUID 排序，未归属最后。状态按待做、进行中、等待审核、完成、取消、归档排列。优先级组从低到高。同组保留原相对顺序。省略 `group_by` 时，非空结果为一个 `key: null` 的平面组，零匹配时 `groups` 为空。

请求上限为 8 KiB UTF-8 JSON、8 层、64 个筛选节点、每个组合 1–16 项、标签 128 字节、最多 3 个不同排序键。`limit` 默认为 50，范围 1–200。版本、未知字段、重复键、显式 `null`、类型错配和超限输入会报错。`has_more` 表示结果还有匹配项，可缩小筛选范围。紧凑 JSON 页最多 32 KiB，超过时整次返回 `result_too_large`。可以降低 `limit` 或通过现有按 UUID 的详细读取查看单个项。

## 后续分期

1. 后续搜索可加入正文索引、排名和访问边界。
2. 软删除恢复如需引入独立墓碑或归档解封机制，须先扩展域状态模型并保持与既有状态机一致。
