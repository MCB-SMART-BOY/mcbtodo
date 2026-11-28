# WorkItem 查询契约

`query` 对原生 v2 WorkItem、v1 Task 和 v1 WorkUnit 使用同一套筛选、排序和分组。周期发生项在 Vault 中已有独立文档时按独立 UUID 参与。每行返回 UUID、来源、标题、有效 Project、直接父项、状态、readiness、revision、优先级、标签、估时、截止和计划起止时间。Project、Inbox、日历事件和时间块继续由原有视图读取。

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

## 文字搜索

CLI `query --search TEXT` 和 TUI `:work-search TEXT` 生成同一个 V1 `text` 谓词，按标题升序和 UUID 平局规则返回前 50 个匹配项。在查询结果中按 `/` 可打开预填搜索命令。MCP 可用 `query_json` 执行同一 AST，TUI 也可保存当前搜索为 Saved View。

输入在去掉首尾空白前最多为 128 个 UTF-8 字节。去空白后须有文字，输入禁止控制字符。双方对每个 Unicode 字符分别取小写，再在标题或任一单独标签中找一个完整子串。内部空白和标点按字面匹配，组合字符按原编码比较。匹配须完整落在标题或一个标签内，字段范围覆盖各种 WorkItem 状态。原有 `:search` 文档选择器继续支持打开源文件。

## 编辑单个 WorkItem

从查询结果选择一行，按 `Enter` 打开属性表单。表单用同一结果行的 UUID、revision 和属性值初始化。`Tab` / `Shift+Tab` 切换字段，`Delete` 清空当前输入，`Enter` 保存改动，`Esc` 放弃草稿。标签使用 JSON 字符串数组，`[]` 清除全部标签。截止日期接受 `YYYY-MM-DD` 或带显式偏移的 RFC 3339，空白输入清除截止日期。估时使用正整数分钟，空白清除。定时计划使用带偏移的 RFC 3339 起止时间，清空两端可清除计划。定时写入须使用与 Vault 时区相符的偏移。

| 来源 | 可编辑字段 |
| --- | --- |
| v1 Task | 标题、优先级、标签、截止 |
| v1 WorkUnit | 标题、优先级、标签、截止、估时 |
| v2 WorkItem | 标题、优先级、标签、截止、估时、定时计划 |

已归档的项只读。提交使用打开表单时看到的 revision，并检查完整候选。冲突时保留草稿并刷新后台查询。可先逐字段核对草稿，再按 `Esc` 返回，使用刷新后的行重新打开并合入修改。显式外部 Vault 经本地 Application 写入。Linux 默认 Vault 的编辑经 Daemon 写入，服务离线时反馈错误并保留草稿。

CLI 使用 `query --search … --json` 或 `query --query-json … --json` 取得待编辑行的 UUID 和 revision，然后提交补丁。

```sh
mcbtodo vault patch-work-item --id UUID --revision REVISION \
  --patch-json '{"title":"新标题","priority":"high","deadline":{"operation":"set","value":{"kind":"date","value":"2026-12-01"}}}'
```

`estimate`、`deadline`、`plan` 使用 `{"operation":"set","value":…}` 或 `{"operation":"clear"}`。`estimate` 的值为正整数，`deadline` 沿用查询行的日期或带时区时刻结构，`plan` 的值为 `{"start":"RFC3339","end":"RFC3339"}`。省略字段表示沿用当前值。身份、归属和关系字段超出补丁范围。CLI 拒绝未知字段、不支持的字段和过期 revision，整笔补丁由一次写入发布。若被编辑的日期或计划映射含有额外 YAML 字段，应用会拒绝替换以保留原数据。

## 批量操作、结构移动与恢复

在查询工作区内可跨筛选累计选取 1–16 个已展示目标执行属性批量补丁、状态变更、恢复或结构移动。每个标记固定记录它被标记时所在查询页的摘要及目标行的 UUID、原观察 revision、直接父项与有效 Project；切换筛选或刷新页面不会静默换用新 revision，也不会在确认时重跑查询。

- TUI 在查询结果中用 `Space` 标记或取消标记行（显示 `[x]`，最多 16 项）。在同一查询工作区内切换到不含已标记项的新筛选时，已标记项及其原观察 revision 继续保留，面板标题与状态栏显示总标记数与隐藏标记数（如 `2 marked (1 hidden)`），并提供 `c` 快捷键与 `:work-batch clear` 显式清除入口。输入 `:work-batch patch JSON`、`:work-batch status STATUS`、`:work-batch restore` 或 `:work-batch move independent|project UUID|parent UUID` 打开审阅弹窗。弹窗展示每个目标（含隐藏项）的 UUID、标题、字段/状态/父项/Project 变动、受影响后代数量以及原显示/当前/拟议 revision。审阅通过时按 `Enter` 确认提交（成功后清除标记），按 `Esc` 取消且不写入任何文档；审阅拒绝或回执态仅支持滚动和 `Esc` 返回。
- CLI 从一次或多次 `query --json` 保存的结果页生成预览并确认（`--query-page` 可重复，上限 16 页；若同一 UUID 在不同页中 revision 或归属不一致则直接拒绝，不静默替换）：

```sh
mcbtodo query --search 'Past date' --json > page-a.json
mcbtodo query --search 'Across midnight' --json > page-b.json
mcbtodo vault work-item batch-preview --query-page page-a.json --query-page page-b.json \
  --select UUID1 --select UUID2 \
  --change-json '{"operation":"patch","patch":{"priority":"high"}}' > preview.json
mcbtodo vault work-item batch-confirm --preview preview.json
```

`--change-json` 上限 4 KiB，支持 `patch`（复用单行属性补丁 schema 规则）、`status`（仅原生 v2 WorkItem，复用 Phase 1 生命周期与依赖完成校验）和 `move`（仅原生 v2 WorkItem，目标为 `{"kind":"independent"}`、`{"kind":"project","id":"UUID"}` 或 `{"kind":"parent","id":"UUID"}`）。

每个目标均明确验证：
- 陈旧 revision、有效 Project/父项漂移、重复 UUID、身份冲突（目标被删除或被非 WorkItem 文档占用）、跨 Vault 重放或篡改预览均在写锁预检阶段整批拒绝，不写入任何选定文档。
- 结构移动校验目标存在性、禁止自父项与父项循环、禁止错误 Project UUID 或将 Project 用作父项、校验已显式声明 `project_id` 的后代不与新有效 Project 冲突，并在预览报告受影响后代数量；仅修改被移动项自身文档，继承 Project 的后代文件保持原字节。移动还受完整层级与 Project 集合的修订守卫保护。
- 恢复（`:work-batch restore` 或 `status: "todo"`）复用 Phase 1 状态机：可将 `completed` 重新打开或撤销 `cancelled` 回到 `todo`，原样保留 UUID、依赖/层级引用、`workflow_revision`、已记录 `evidence` 与 Markdown 正文；`archived` 保持只读并拒绝修改；依赖未满足时拒绝完成。

提交语义：预览不获取写锁且不写磁盘。确认时在既有写锁（Daemon 路径为非阻塞锁，占锁返回 `Conflict`）下重新验证全部目标与守卫，任何预检失败返回 `rejected` 且零写入；预检通过后按序执行逐文档原子替换前缀，遇首个失败或目录同步未确认即停止，按 UUID 逐项报告 `published`、`unchanged`、`published_unconfirmed`、`failed` 或 `skipped`，已发布的有效前缀保持 Vault 一致，用户刷新查询后可安全重试剩余项。

## Saved Views

CLI 和 TUI 从 `~/.config/mcbtodo/saved-views.toml` 读取同一套定义。缺少文件时，自定义目录为空。ID 为 1–48 个小写 ASCII 字母、数字或连字符，以字母开头并以字母或数字结尾。显示名称为 1–96 个 UTF-8 字节，无首尾空白和控制字符。最多可保存 64 个自定义定义。

```toml
version = 1

[views.due-review]
name = "到期工作"
layout = "list"
query_json = '{"version":1,"filter":{"op":"due","test":{"op":"through","value":"today"}},"sort":[{"by":"due","direction":"asc"}],"group_by":"project"}'
```

`list` 是首期唯一的布局，也是缺省值。无 `group_by` 时显示平面列表，有 `group_by` 时显示单层分组。布局沿用同一查询页的上限和顺序。配置拒绝未知字段、重复 ID、未支持的版本或布局，以及无效的 V1 查询。

| 操作 | CLI | TUI |
| --- | --- | --- |
| 列出 | `mcbtodo saved-view list` | `:saved-view`，用 `↑` / `↓` 定位并按 `Enter` 打开 |
| 打开 | `mcbtodo query --view ID --json` | `:saved-view open ID` |
| 创建 | `mcbtodo saved-view create ID --name NAME --query-json 'JSON'`，也可用 `--preset ID` 提供 AST | `:saved-view create ID NAME \| JSON` |
| 保存当前查询 | 用相同的 JSON 或预设创建 | `:saved-view save ID NAME` |
| 修改 | `mcbtodo saved-view update ID --name NAME` 或 `--query-json 'JSON'`，两者可合用 | 打开定义后用 `:saved-view update NAME`、`:saved-view update \| JSON` 或 `:saved-view update NAME \| JSON` |
| 移除 | `mcbtodo saved-view remove ID` | 打开定义后用 `:saved-view remove` |

`today`、`overdue`、`next`、`waiting` 和 `completed` 保留为内建 ID，定义只读。自定义文件出错时，CLI 可直接按内建 ID 查询，TUI 选择器也会报告错误并保留内建项。查找不存在的 ID 会报错。修改保留 ID，显示名称可重复。

配置保存查询定义。每次打开时重新执行，查询时钟和 Vault 由当前请求决定。`--as-of RFC3339` 或 `:saved-view open ID RFC3339` 可冻结该次查询。TUI 在创建、保存或修改成功后使用实时钟打开。`r` 重新查数据，按 ID 重开则也重新读取定义。失效的 Project UUID 可保留在定义中，按上文的筛选规则查询，例如仅匹配该 Project 的条件返回零行。

修改和移除会比较读取时的配置字节。并发编辑冲突后，重新打开定义并确认编辑。无效的配置须先修复文件。应用保存会重新生成 TOML，手工注释与排版可能变化。配置位置、权限和备份范围见[存储与同步](storage-and-sync.md#saved-views-configuration)。

## 后续分期

1. 后续搜索可加入正文索引、排名和访问边界。
2. 软删除恢复如需引入独立墓碑或归档解封机制，须先扩展域状态模型并保持与既有状态机一致。
