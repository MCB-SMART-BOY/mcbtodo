# 日历、空闲窗口和重复任务

只想安排一件工作时用 [`mcbtodo schedule`](daily-loop.md)。需要回答“某天还有多久可以安排”时，先定义工作时段，再看已占用的时间。截止日期和发生日期能提醒你做事，只有带占用语义的时段才会扣减空闲时间。

沿用[文件库练习](daily-loop.md#准备默认工作区)时，先恢复同一个 `notes_home` 和两个函数。排期后，在完成「编写交付说明」前先做下面的检查。普通终端直接调用 `mcbtodo` 可能读到日常库。

```sh
notes_cli calendar --daemon --date 2026-12-18 --json
notes_cli --vault "$notes_home/.mcbtodo/vault" calendar --date 2026-12-18 --json
```

两个结果都应包含「编写交付说明」的 09:30–10:30 时段。第一条查询服务，第二条读同一库的文件。若不同，先核对服务和路径。**下文命令面向已经选定的日常库或显式外部库。** 在练习中继续用 `notes_cli`，遇到 `--vault` 则明确给出 `"$notes_home/.mcbtodo/vault"`。外层 Bash 会先展开 `$HOME`，不能把它当作练习目录。

## 从月历进入议程

宽屏的 Month 首页并排显示月历与选中日期的议程。顶部显示选中日期、`t` 回到今天，以及 `Space u d`、`Space u w`、`Space u m` 日／周／月入口。切换视图保留选中日期。`>` 标识选中日，方括号标识今天，`*`、`!`、`.` 标识占用、期限和其他安排，单色下仍可辨认。

`Enter` 或 `Tab` 从 Month 进入当天议程，`j/k` 选择条目，`Enter` 打开详情。`Esc` 先关闭操作菜单或其他覆盖层，再关闭详情或取消日期选区，最后回到上一层。返回同一天的 Month 后，重新进入议程会恢复原条目。`Tab`／`Shift+Tab` 可在 Month 和其议程之间切换。窄屏沿用相同操作逐层打开。可在命令提示符输入 `:calendar open`、`:calendar pane`，或经 `F5` 查找同一命令。

| 操作 | 默认按键和反馈 |
| --- | --- |
| 移动与选择 | `hjkl` 或方向键移动，`v` 选择日期范围，`Enter` 查看议程 |
| 看两周安排 | `Space u` 进入 Timeline。`h/l` 切换日期，`j/k` 选择项目。时间轴从焦点所在周开始，显示 14 天 |
| 修改图中的直接依赖 | 在 Graph 用 `v/x` 选择前置，移动到依赖它的工作，用 `a` 添加、`d` 移除。先核对方向和受影响的阻塞状态，`y` 确认，`Esc` 取消 |
| 修改源文档 | `e` 按 `$VISUAL`、`$EDITOR`、`hx` 的顺序查找编辑器。`r` 重载。校验失败时，前台保留上一次有效视图，服务端日历显示查询错误 |

在月历选中日期后按 `Space t b`，为 WorkUnit 安排精确时段。在 Linux 默认 Vault 中，后台服务按工作区设置的时区保存时间块。创建期间若 WorkUnit 有新修订，需重载并重新选择。

按 `Space c r` 可创建默认 Vault 的单次提醒，输入带偏移的 RFC 3339 时间戳，例如 `2026-11-21T09:00:00+08:00`。偏移必须与 Vault 时区相符。在 Outline 选中 Task 或 WorkUnit 后创建，提醒会自动关联该对象。周期提醒可通过 `mcbtodo vault create-reminder` 或 MCP 提案创建。

单独按 `Space` 可浏览操作菜单。方向键滚动，`Home` 和 `End` 跳到首尾，
`Esc` 返回原视图。`Space u`、`Space t` 等快捷键仍可直接执行。

## 查看日历和导出 iCalendar

在 Linux 上，默认 Vault 的 TUI 月历、周历、日历、议程、Timeline、大纲、Inbox 和 Graph 从 `mcbtodo serve` 读取。Graph 的依赖编辑预览与确认也经由服务。服务离线时会显示启动提示，TUI 菜单仍可使用。服务恢复后按 `r` 重试。议程日期范围最多 366 天，结果过大时请缩小日期范围。通过 `--vault` 打开的外部 Vault 和非 Linux 前台模式从本地读取。

请配套更新 TUI 和 daemon。默认时区下，日历、依赖图、大纲和搜索共享同一次读取，提醒也随这次更新刷新。日常自动刷新按文件变化更新，显式重载会重新核对整个 Vault。用其他工具直接改写文件后，如果暂时没看到变化，可执行 `:reload`。默认服务约每 30 秒复核一次，具体时刻受主循环调度影响。详见[多视图更新与性能测量](vault-views.md)。

Linux 上，`mcbtodo calendar --date 2026-11-25 --json` 和 `mcbtodo calendar export-ical` 默认通过 Daemon 查询，支持 `--timezone`。导出时按首尾日期都包含在内计算，服务最多接受 366 天。服务离线会报错。显式传入 `--vault PATH` 可直接读取指定目录，即使该路径指向默认 Vault。非 Linux 平台默认直接读取。

```sh
mcbtodo calendar --date 2026-11-25 --json
mcbtodo calendar export-ical --from 2026-11-01 --through 2026-11-30 --output november.ics
mcbtodo --vault "$HOME/.mcbtodo/vault" calendar --date 2026-11-25 --json
```

脚本可保留 `calendar --daemon` 强制要求服务，不能和 `--vault` 合用。导入 `calendar import-ical PATH` 仍直接在所选 Vault 的写锁内核对并发布整批活动，服务按外部变化接收。大纲命令仍需显式使用 `mcbtodo outline --daemon` 才会查询服务。

Linux 默认 Vault 的 TUI 在后台读取日历。加载中会显示当前日期和视图，仍可切换日期、返回或退出。新窗口只有收到完整结果后才显示条目。服务明确拒绝 `calendar_stream` 这个请求类型时，[当前客户端](../crates/protocol/src/client.rs)会尝试单帧查询，整月数据可能超过 IPC 大小限制。请将客户端和 Daemon 更新到同一构建。

### iCalendar 能往返哪些数据

导出和导入的覆盖范围不同。要可恢复地保留原始工作，请先做[工作区备份](migration.md)。

- `calendar export-ical` 在指定日期窗口导出。日期使用排他式 `DTEND`，精确时段统一用 UTC，截止日写作 `VTODO/DUE`。活动期、任务发生项、活动、时间块和期限保留 `X-MCBTODO-KIND`、`X-MCBTODO-ID`。省略 `--output` 则写标准输出。
- `calendar import-ical PATH` 只接收能表达为独立日历活动的 `VEVENT`，支持全天日期、UTC 与 IANA 时区。上面两项来源属性不影响 UID 身份。遇到 `VTODO`、未知扩展、内嵌 `VTIMEZONE`、重复属性或规则、浮动时刻、夏令时歧义或缺口时拒绝导入。
- UID 映射为稳定 UUID。先验证整批，再交换目录。重复导入同一 UID 会因目标已存在而整批失败。

## 截止日和提醒

提醒由 Daemon 扫描默认 Vault。外部 Vault 可以改截止日，创建提醒会被拒绝。

用 `mcbtodo vault set-deadline --id UUID --date YYYY-MM-DD` 设置 Project、Task 或 WorkUnit 的日期截止日。用 `mcbtodo vault clear-deadline --id UUID` 清除。写入会基于当前读取到的文档 revision 检查冲突。

TUI 选中 Project、Task 或 WorkUnit 后，按 `Space d` 或输入 `:deadline` 打开同一个截止日期表单。按 `Delete` 清除，按 `Enter` 保存。在 Linux 默认 Vault 中，表单经后台服务读取和保存。若文档已更新，按 `r` 刷新 revision，核对表单后再保存。通过 `--vault` 选择外部 Vault 时，表单直接编辑该 Vault。

下面是在默认库创建一次性提醒的写入示例。替换为未来时间，使用与 Vault 时区匹配的偏移。

```sh
mcbtodo vault create-reminder --title "复核" \
  --schedule '{"kind":"once","at":{"value":"2026-12-21T09:00:00+08:00","timezone":"Asia/Shanghai"}}'
```

每周提醒则将 `--schedule` 的参数换成以下 JSON。加 `--target UUID` 可关联 Task 或 WorkUnit。提醒保存在 `reminders/<uuid>.md`，目标关闭后停止投递。

```json
{
  "kind": "recurring",
  "rule": {
    "start": "2026-12-21", "time": "09:00:00", "timezone": "Asia/Shanghai",
    "frequency": "weekly", "interval": 1,
    "dst": {"gap": "skip", "fold": "earlier"}
  }
}
```

## 日期边界、重复事件和任务实例

活动期与截止日作为日历标记。全天日期区间包含首日和末日，精确时间段的结束时刻不计入占用。精确时间使用带 UTC 偏移的时间戳和 IANA 时区，夏令时重复时刻由偏移确定。

日历事件通过 `recurrence` 声明日重复或周重复（`daily`、`weekly`）。`interval` 取正整数，`start` 对应 `when.start` 的当地日期。可选的 `through` 包含最后一个锚定日期。

| 情况 | 展开方式 |
| --- | --- |
| `date_span` | 保留日期跨度 |
| `date_time_span` | 按模板时区当地时间开始，保持实际经过时长。首个实例保留显式偏移 |
| 夏令时跳时 | `dst.gap` 选 `skip` 跳过，或 `next_valid` 移到缺口后第一个有效时刻 |
| 时钟回拨 | `dst.fold` 选 `earlier` 或 `later`，只生成一个实例 |

查询返回与窗口相交的完整实例，按显示时区展示。起止日期相差最多 366 天，每条规则单次最多展开 1,024 个相交实例。超出会报错。日历展开不会创建额外 Markdown。

重复人工任务与日历事件不同，任务规则保存在 Task 模板中，明确物化后每个发生日期成为独立 Task Markdown 文件，实例有自己的 UUID、状态和截止日期。模板和实例以 `recurrence` / `occurrence` front matter 字段区分。实例 UUID 由模板 UUID 和日期通过 UUID v5 稳定计算。物化范围最多 366 天，重复运行会返回既有实例而不覆盖其状态。

```sh
mcbtodo vault capture --project PROJECT_UUID --title "Weekly review" \
  --recurrence '{"start":"2026-11-20","through":"2027-12-31","frequency":"weekly","interval":1,"dst":{"gap":"skip","fold":"earlier"}}'
mcbtodo vault materialize-task-occurrences --template TASK_UUID \
  --from 2026-11-20 --through 2026-12-31
```

实例可以像普通 Task 一样编辑和完成。Vault 验证器会校验实例是否引用有效模板、是否与模板同属一个 Project，以及稳定 UUID 是否与模板和日期匹配。任务发生项会以非忙碌的日期标记出现在日历中。

## 工作时段与独立时间块

`mcbtodo availability` 直接操作所选 Vault。在 `hours.json` 中声明工作时段，例如
`{"timezone":"America/New_York","weekly":{"tuesday":[{"start":"09:00","end":"12:00"},{"start":"13:00","end":"17:00"}]}}`。
可用 `overrides` 按日期替换整天时段，空列表表示当天休息。将下面的 `SCHEDULE_UUID` 换成新建时段表的 UUID，`WORK_ITEM_UUID` 换成已有工作项的 UUID。命令将写入 `./my-vault`。

```sh
mcbtodo --vault ./my-vault availability set --id SCHEDULE_UUID --file hours.json
mcbtodo --vault ./my-vault availability show
mcbtodo --vault ./my-vault --timezone America/New_York availability windows --from 2026-11-10 --through 2026-11-10
mcbtodo --vault ./my-vault availability blocks --target WORK_ITEM_UUID
```

更新工作时段时传入 `availability show` 返回的 UUID 和 `--revision`。可用
`--start` 和 `--end` 两个带偏移的 RFC 3339 时刻查询日内半开区间。
可用时间输出工作窗口、合并后的 Busy 区间及来源、剩余空闲窗口与非占用的业务日期。
配置缺省时工作时段为空。旧日历活动、内嵌 Busy 块和原生 `planned_time` 继续参与占用计算。

### 预览并确认多个时间块

以下是修改文件的结构示例。将 UUID、revision 和时段替换为当前库中的值，先在副本验证。

先用 `vault list-work-items --id <WORK_ITEM_UUID>` 读目标 revision。`draft.json`
可以包含多个 `changes`，每个新块有自己的 UUID，同一目标只提供一个 revision。

```json
{
  "targets": {"71000000-0000-4000-8000-000000000005": "<WORK_ITEM_REVISION>"},
  "changes": [{
    "title": "Write analysis",
    "block": {
      "id": "71000000-0000-4000-8000-000000000101",
      "target": "71000000-0000-4000-8000-000000000005",
      "span": {"start": "2026-11-10T09:00:00-05:00", "end": "2026-11-10T10:00:00-05:00", "timezone": "America/New_York"}
    }
  }]
}
```

```sh
mcbtodo --vault ./my-vault availability preview --file draft.json > review.json
# 确认前核对 review.json 中的编号、时间和修订。
mcbtodo --vault ./my-vault availability confirm --file review.json --yes
```

确认后重跑上面的 `availability windows`。若当天没有其他占用，示例的 `total_available_minutes` 会从 420 变成 360。预览阶段仍然是 420。

确认时在 Vault 写锁内重新检查所有块和占用。发生冲突或 revision 变化时，重新读取并预览整批。
编辑时从 `availability blocks` 读取 `block` 和 revision，在 `changes` 条目中传入
`expected_revision` 并省略 `title`。取消时只将 `block.status` 改为 `cancelled`。
日期范围可用 `blocks --from … --through …` 展开有效发生。周期块可配置有限
`recurrence` 与按原本地日期和 fold 标识的 `exceptions`，写入端需要校验全系列。

已投入的时间另见[专注计时与日报](focus-reports.md)。

[返回文档目录](README.md)
