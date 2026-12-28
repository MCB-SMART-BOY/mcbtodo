# 工作区、原生 WorkItem 与直接编辑

新根的创建、排期和完成见[单根 SQLite 指南](workspace-root.md)。本文记录[旧 Markdown 布局](vault-markdown.md)下的 Tasks 与 Projects 面板、原生 WorkItem 字段和直接编辑命令。请在临时 HOME 和[固定回归输入](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/vault)的副本里试用。示例里的 UUID 和 revision 占位符须换成实际查询结果。

[跨类型工作项查询](workitem-query.md)覆盖筛选、排序、保存视图、编辑和批量移动。`mcbtodo query` 与工作台的 `mcbtodo next` 有各自的对象范围。

## 任务与项目工作区

从日历按 `Space u s` 打开 Tasks，按 `Space u p` 打开 Projects。两者分别记住面板焦点、所选对象和当前查询。

| 默认按键 | 操作 |
| --- | --- |
| `1` / `2` / `3`，`Tab` / `Shift+Tab` | 切换 List、Tree、Board，保留各面板的选择 |
| `Enter` 或 `i`，`Esc` | 打开 Inspector，关闭后回到来源面板 |
| `n`，输入标题，`Enter` | 快速捕获。Tasks 默认创建独立任务。Tree 选中项目或父任务时创建其下级 |
| `p`，`Tab` 切字段 | 修改选中的原生 WorkItem，包括优先级、截止日期、估时和计划时间 |
| `c` / `o`，`[` / `]` | 完成、重开，或移动到相邻状态。Board 会跟随变更后的任务 |
| `s` / `f` | 切换共享 Saved View，或按选中的项目限定范围 |
| `F5` / `u` | 搜索可用命令，或查看最近一次可撤销变更 |

Undo 保存本次 TUI 会话最近 32 项可逆变更，包括属性表单保存和工作区内支持逆向转换的状态变更。先用 `u` 查看目标，再按 `Enter` 确认或 `Esc` 取消。创建、依赖、提案和工作流审批均有各自的操作路径。撤销与修改都校验观察到的 revision。属性表单遇到冲突会保留草稿，可复制草稿内容并退出表单，再从新修订重新打开。

默认及项目范围查询各取前 50 条结果。可用 Saved Views 缩小范围。各面板在窄屏上逐个显示，切换键一致。实测步骤、按键数和复现命令见 [Phase 3 工作区证据](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/phase3-pane-workspace/report.md)。

## 搜索和命令面板

按 `/` 可按名称、源文件路径或完整 UUID 搜索 Project 和 WorkItem（包括 Task 与 WorkUnit）。用上下键选择，Enter 切换到 Outline 并聚焦该对象，Esc 取消并保留原焦点。Linux 默认 Vault 的搜索与 Outline 共用同一份服务响应。

| 目的 | 输入 |
| --- | --- |
| 视图切换 | `:view month`，也可换成 `week`、`day`、`agenda`、`outline`、`graph`、`timeline` 或 `workflow`。支持直接输入视图名称 |
| 搜索与定位 | `:search 文字`、`:today`、`:date YYYY-MM-DD` |
| 计时 | `:timer status`，另有 `start`、`pause`、`stop` |
| 提案 | `:proposals`、`:proposal` 或 `Space a`。列表里用 `:proposal refresh` 或 `:proposal review` |
| 重载与帮助 | `:reload`、`:help`、`:quit` |

## 提案审阅

提案审阅的五个命令共用 TUI Command Registry，保留原有键位覆盖与命令别名。提案列表或详情中按 `F4` 打开可用操作菜单。用 `j`/`k` 或方向键选择，按 Enter 执行，按 Esc 回到原处。列表刷新失败时显示不可用，可通过菜单、`r` 或 `:proposal refresh` 重试，成功后按 UUID 恢复上次选中的提案。

对当前显示的 `pending` 提案，可用 `a` 或 `:proposal approve` 批准，也可用 `x` 或 `:proposal reject` 拒绝。`applying` 的工作流发布提案只支持重新批准，其他 `applying` 提案以及已结束的提案为只读。批准须输入 `apply` 确认。若同一 UUID 的提案在打开详情后发生变化，即使已到确认步骤，也需回到列表按 Enter 重新审阅。

## 从大纲进入图和历史记录

`:create project|task|work-item|event|deadline|reminder|time-block` 和 `Space c` 创建菜单打开同一组表单。`:reminder` 和 `:time-block` 也是可用的简写。按表单提示填写后再按 Enter 提交。

在 Graph 中用 `v` 或 `x` 选择前置 WorkUnit，然后将焦点移到目标。`a` 和 `:graph add-dependency` 打开同一份新增依赖预览，`d` 和 `:graph remove-dependency` 打开移除预览。检查预览后用 `y` 或 Enter 提交。

在 Outline 中选中 Project 后，按 `Space c t` 或输入 `:create task` 可捕获 Task。若默认 Vault 的 Outline 正在加载，TUI 会等待当前快照再打开表单。这期间按 `Esc` 或继续操作可取消等待。已有焦点按 UUID 恢复，原 Project 消失时需重新选择。表单显示目标 Project 名称，并用同一快照的 UUID 和 revision 保存。若该 Project 已被修改，服务会拒绝写入并保留草稿。创建成功后会切换到 Outline 并聚焦新 Task。

在 TUI 中输入 `:create work-item`，或在创建菜单按 `w`。在 Outline 选中 Project 时创建项目根项，选中 WorkItem、Task 或 WorkUnit 时创建其子项。其他视图默认创建独立根项，也可随时输入 `:create work-item root`。表单显示目标，保存后 Outline 聚焦新 UUID。若目标在表单打开后被修改，提交会保留草稿。请重新打开表单以选用当前 revision。

在 Outline 选中原生 WorkItem 后，默认按 `c` 可直接完成当前活动项，也可通过 `F4` 上下文菜单、`F5` Command Palette 或命令行 `:work-item complete`、`:work-item reopen`、`:work-item cancel`、`:work-item evidence` 执行同一组注册命令。重新打开已完成或已取消的项会把它恢复为 `todo`，保留 UUID。

CLI 可用 `vault list-work-items --id <UUID>` 取得 revision，再用 `vault set-work-item-status --id <UUID> --revision <REVISION> --status completed` 提交。重新打开时传 `todo`，取消时传 `cancelled`。遇到过期 revision，先重新读取并确认当前内容。

在同一行执行 `:work-item history`，按写入顺序查看记录的完成和重开，以及带时区偏移的时间。方向键滚动，Esc 返回 Outline。记录随 Markdown 保存，重启后仍可查看。旧文档或旧版本执行的变化可能没有记录。

## 前置依赖与父子关系

`parent_id` 回答“这项工作属于谁”，`depends_on` 回答“先完成什么”。修改后再次读取 revision。

原生 WorkItem 的 `depends_on` 可以引用原生项、Task 或 WorkUnit。只有 `completed` 的前置满足依赖。取消的前置仍会阻塞后继，重新打开前置也会重新阻塞尚处于活动状态的后继。父子关系本身不会产生依赖。完成 WorkUnit 使用[日常完成命令](complete-pipelines.md)。

在 Outline 选中原生 WorkItem，输入 `:work-item add-dependency PREREQUISITE_UUID` 建立依赖，或输入 `:work-item remove-dependency PREREQUISITE_UUID` 移除依赖。前置可以属于其他 Project。Outline 保存后会重新计算阻塞状态并保留所选项。CLI 使用下列命令，每次编辑使用最新查询返回的 revision。

```sh
mcbtodo vault list-work-items --id WORK_ITEM_UUID
mcbtodo vault add-work-item-dependency --id WORK_ITEM_UUID --revision REVISION --prerequisite PREREQUISITE_UUID
mcbtodo vault remove-work-item-dependency --id WORK_ITEM_UUID --revision NEW_REVISION --prerequisite PREREQUISITE_UUID
```

重复添加会被拒绝。移除已存在但未被该项引用的前置会保留原文件和 revision。已完成项的编辑要求变更后的前置全部已完成。

### 创建与检查归属

```sh
mcbtodo vault create-work-item --title "Review the release plan"
mcbtodo vault create-work-item --title "Release checklist" --project PROJECT_UUID
mcbtodo vault create-work-item --title "Check the archive" --parent WORK_ITEM_UUID
mcbtodo vault list-work-items --all-schemas
mcbtodo vault list-work-items --id WORK_ITEM_UUID
```

子项通过 `parent_id` 继承根项的 Project 归属。`list-work-items` 以 JSON Lines 输出所有原生 WorkItem，`--all-schemas` 加入 Task 和 WorkUnit，`--id` 可跨类型查找。查询与 Outline 共用 UUID、父项、有效 Project 和 revision。

详细查询还返回估时、计划、依赖 UUID、Workflow Binding 和 Evidence。MCP 的只读 `list_work_items {}` 和 `get_work_item {"id":"UUID"}` 返回相同的行。

Linux 默认 Vault 的创建由 Daemon 保存，写锁被占用时可在释放后重试。显式选择外部 Vault 使用相同的本地写入入口。

## 字段能力、估时与证据

详细查询的 `work_item.field_capabilities` 标记各字段为 `present`（有值）、`default`（未设置或列表为空）或 `no_corresponding_field`（来源 schema 无对应字段）。`native_command_write` 表示原生命令的字段写入能力，当前支持原生 WorkItem 的估时、单段计划和依赖。补丁可改的字段按来源列在[单项编辑指南](workitem-query.md#编辑单个-workitem)。

原生 WorkItem 的估时以正整数分钟记录，WorkUnit 已记录的零分钟照原值返回。`planned_time` 的起止时间使用 RFC 3339，偏移须匹配写入所用的 Vault 时区，结束时间须晚于开始时间。Calendar 将 `planned_time` 显示为忙碌时间块。`active_period` 和 `deadline` 为非忙碌计划信息，显式 `time_blocks` 保留各自的占用标记。每次写入都使用 `vault list-work-items --id` 返回的最新 revision。

```text
mcbtodo vault set-work-item-estimate --id WORK_ITEM_UUID --revision REVISION --minutes 45
mcbtodo vault set-work-item-plan --id WORK_ITEM_UUID --revision NEW_REVISION --start 2026-11-25T09:00:00Z --end 2026-11-25T10:00:00Z
mcbtodo vault work-item-evidence --id WORK_ITEM_UUID
```

清除字段可用 `clear-work-item-estimate` 和 `clear-work-item-plan`，同样需要 `--id` 和 `--revision`。

在 TUI Outline 选中项后，可用 `:work-item estimate 45`、`:work-item plan START END`，或在 `estimate` 和 `plan` 后输入 `clear`。`:work-item evidence` 打开可滚动的 Evidence 面板，显示对应 Markdown 中记录的 Workflow Binding 和运行步骤引用。查询也支持 WorkUnit。

## 保存和切换查询

以下命令在临时 HOME 中创建、修改和删除视图，查询时只读仓库里的 Markdown 文件。从仓库根目录运行。

```sh
(
    set -e
    demo_home=$(mktemp -d)
    export HOME="$demo_home"
    mcbtodo saved-view create review-next --name '下一个就绪项' --preset next
    mcbtodo saved-view list
    mcbtodo --vault tests/fixtures/vault --timezone Asia/Shanghai query --view review-next --json
    mcbtodo saved-view update review-next --name '就绪工作'
    mcbtodo saved-view remove review-next
)
```

TUI 用 `:saved-view` 选择，或用 `:saved-view open review-next` 直接打开。`:saved-view save review-next 就绪工作` 可保存当前筛选。定义在同一用户下跨重启保留，相对日期在查询时计算。完整语法见[保存视图](workitem-query.md#saved-views)。

## 项目模板和 Inbox 分流

Linux 上，TUI 将默认 Vault 的 Task 捕获以及 Project、Deadline 和全天事件创建交给 `mcbtodo serve` 保存。服务未启动时表单会保留，启动服务后可以提交。若请求发出后连接中断，TUI 会提示核对对应的 UUID，再决定是否重试。显式选择其他 Vault 时，这些操作由前台直接保存。macOS 和 Windows 也走前台保存路径。

以 [Rust OS 回归输入](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/vault/projects/rust-os/project.md)为参考。每个对象分配唯一 UUID，正文第一条非空行写 `# 标题`。常用文档路径如下。

| 文件 | `schema` |
| --- | --- |
| `projects/*/project.md` | `mcbtodo.project/v1` |
| `projects/*/tasks/*.md` | `mcbtodo.task/v1` |
| `projects/*/units/*.md` | `mcbtodo.work-unit/v1` |
| `work-items/*.md` | `mcbtodo.work-item/v2` |
| `calendar/*.md` | `mcbtodo.calendar-event/v1` |
| `inbox/*.md` | `mcbtodo.inbox-entry/v1` |

以 UUID 建立引用。重命名时遵守所属目录和固定文件名，运行 `mcbtodo validate` 检查 YAML、时间范围、引用、归属、父项环和依赖环。需要检查整个目录是否识别完整时，另跑 [`vault coverage`](migration.md)。

快速捕获无须先选择 Project。`list-inbox` 输出 JSON Lines。在 TUI 的 Inbox 中按 `t` 可选择 Project。Linux 默认 Vault 由服务读取 Inbox 和 Project 列表，并检查打开选择器时看到的 Inbox revision 后执行分流。

分流从 Inbox 标题、正文和标签创建 Task，并在原条目写入 `project_id` 保留来源。Task UUID 从 Inbox UUID 稳定派生。若在发布 Task 后中断，重试会验证并复用完全相同的 Task。目标文件与预期不符或 Inbox revision 过期时，服务拒绝覆盖。

```sh
mcbtodo vault capture-inbox --title "Check the backup design" --body "Review recovery cases"
mcbtodo vault list-inbox
mcbtodo vault triage-inbox --id INBOX_UUID --project PROJECT_UUID
```

旧文档与原生 WorkItem 可在同一库内读取。需要转换时请先看[迁移预演](migration.md)。

[返回文档目录](README.md)
