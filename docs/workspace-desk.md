# 今天在一个 Scope 中工作

在 Linux 上以工作区所有者身份运行下方演练。具名 User 的授权和范围约束见 [Scope Shell](scope-shell.md)。CLI、终端、桌面与 MCP 共享同一个 SQLite 根。开会时可以用桌面查看今天，回到终端修改一项，交给另一个客户端拟定下午的计划。切换入口后仍能找到同一份计划。计划保存在工作区，未发输入留在当前窗口，对话保存在本机。

## 多个桌面窗口

Linux 上由桌面端自动启动的附属服务可供多个已认证的本机桌面进程共用。先启动的窗口退出后，其他连接仍可继续工作。最后一个持有该服务的客户端离开后，附属服务自动退出。独立启动的服务不随窗口关闭。升级时应同时更新核心和桌面端，并正常结束旧版附属服务。真正断线时仍要重连，提交结果不明时先检查回执，避免重复写入。

配套的 Desktop 启用收件功能后，可以把同一条收件转为工作并同时安排时段。服务校验权限、原收件标识、工作区版本和时段有效性后一次性提交。已有工作可以与它并行。任何一步失败，原收件保持不变。单独的转换和移动仍各自立即生效。

## 从空库开始

按[安装说明](../distro/README.md#按平台安装)安装核心 0.12.3，需要图形界面时配套使用 Desktop 0.16.0。也可分别从各自仓库构建[核心程序](../examples/README.md)和 [GPUI 桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop)。命令示例假定程序都在 PATH 内。练习请选新的空目录。已有 SQLite 工作区请先阅读[升级和回退](release-0.12.3.md#升级和回退)，保留原件。Markdown 库不会自动转换。

如果刚完成[影展练习](first-project.md)，可先在原库打开工作台。下面另建一个工作室，使用两个新的 Bash 窗口，确保核心、桌面和 jq 在 PATH 的绝对目录里。在第一个终端准备一个隔离的 HOME，把第一行输出的路径也用于第二个终端。Daemon 保持运行。

```sh
demo=$(mktemp -d)
printf '%s\n' "$demo"
cd "$demo" || exit 1
unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR
export HOME="$demo" XDG_CONFIG_HOME="$demo/config"
export XDG_DATA_HOME="$demo/data" XDG_STATE_HOME="$demo/state" XDG_CACHE_HOME="$demo/cache"
mcbtodo workspace init 工作室
mcbtodo serve
```

在第二个终端将第一行的示例路径换成上一步的输出。这里用 jq 从回执里读出 Scope 身份。

```sh
demo=/tmp/示例目录
cd "$demo" || exit 1
unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR
export HOME="$demo" XDG_CONFIG_HOME="$demo/config"
export XDG_DATA_HOME="$demo/data" XDG_STATE_HOME="$demo/state" XDG_CACHE_HOME="$demo/cache"
mcbtodo add 回顾本周
design=$(mcbtodo workspace scope 产品设计 | jq -er '.created[0]')
mcbtodo workspace scopes
mcbtodo --scope "$design" add 评审原型
mcbtodo --scope "$design" add 发布规范 --after 评审原型
mcbtodo --scope "$design" why 发布规范
mcbtodo --scope "$design" tui --chat
```

也可以运行 `mcbtodo-desktop --scope "$design" --chat`，或省略 `--chat` 从工作台开始。所有者的日常 CLI 允许服务离线时独占打开根。终端交互和桌面可[按需启动服务](../deploy/systemd/README.md)，MCP 和具名会话使用已有服务。已连接后写入中断，客户端不会改走离线路径重交。

`--vault PATH` 只指定本次目标。要切换后续启动的工作区，退出使用旧库的客户端并停止原服务，再用 `mcbtodo --vault PATH workspace use`。也可打开 `mcbtodo-desktop --choose`，选择并确认现有工作区。设备在 `~/.mcbtodo/state/workspace.json` 记录路径和根身份。选中的库不可用时请重新选择，程序不会改用另一个库。显示时区依次取显式参数、本机配置、`TZ`、可识别的系统时区和 UTC。

## 用一周核对范围

在 SQLite 工作区用 `mcbtodo week --date 2026-12-24 --timezone Asia/Shanghai --json` 查看 12 月 21 日周一至 27 日周日。未给日期时取显示时区的今天。可在命令前指定范围，例如 `mcbtodo --scope 范围UUID week --json`。

- 落在这周的截止日和与这周相交的[所有时段](workspace-segments.md)都计入。另收录仍在处理的收件、在这周之前已逾期的工作，以及没有截止日且从周一起没有任何时段的工作。按首次排期或截止日期分组。相同工作只出现一次，已完成的排期也可以回看。
- 所有者不选范围时可汇总全库。指定范围后仅看归属或直接收录的工作。普通成员票据始终遵守绑定范围及其读取授权，只看直接归属的工作。周视图不包含资料正文或私人对话。
- 用 `id` 区分同名工作，`home` 表示归属，`targets` 是当前视图内可选择的目标，`can_draft` 与 `can_write` 分别表示起草和写入权限。归属与收录不互相代替。起草时每个范围分别确认，提交时仍要复核最新游标和授权。

## 三个页面和一个操作环境

- **工作台**把待处理、可执行和时间轴放在一起。过期、昨天遗留、未排期和受阻的工作可能重合，日清单只列一次。桌面和终端都能在清单与时间轴上定位同一项，桌面选中后可在日程、工作项、关系图和画布间继续查看同一项。只有实际占用当天时段的工作才上时间轴。截止日不占时长。收件项先用 `mcbtodo inbox` 整理归档。
- **桌面排期**时，把工作项拖到周时间轴。新时段默认一小时，改期保留原时长。按 Esc 可中止拖动。需要精确到分钟时，选中工作并点空白时段，在详情栏修改后保存。同一时段可以安排个人工作、标注给他人的工作或不同范围内的工作。单项排期直接保存。会话里的 Agent 仍须获得工具授权和逐次写入批准。
- **会话**是独立页面。工作台按 `c` 进入，`Ctrl+L` 直达。[终端工作台](tui-daily.md)用 `Esc` 返回原页，`Ctrl+B` 回到今日。输入“下一步”查看至多五项可做的工作。`/why` 解释焦点项的前置。本机保留每个对话最近 100 条消息。CLI 和 TUI 用 `/ask` 提问，GUI 选用 Agent 后直接输入文字。输入 `/agent local` 回到本机记录。详见[连接 OpenCode 和 Codex](scope-shell.md#连接-opencode-和-codex)。
- **共享计划**可用 `Ctrl+P` 打开。桌面在当前工作台侧栏审阅，点差异标题回到对应工作。草稿、选择、修改、采纳和撤回按计划身份共享。机器换了接入方式也能继续审阅。计划来源只说明从哪个入口起草。
- **切换范围**在桌面点左上角的范围名称或按 `Ctrl+Shift+S`，`Ctrl+S` 管理目录和资源。在终端工作台按 `s`，或在会话按 `Ctrl+S`。也可以输入 `/scopes` 和 `/scope 2`。编号只对当前目录顺序有效。脚本请用 UUID。切换会保留各范围的本地消息、未发送内容、所选日期、焦点和计划，取消待确认动作。重返时重新读取工作区。

根 Scope 也能打开自己的会话。以下介绍所有者的视图。具名会话只看到直接归属绑定范围的工作。所有者的范围工作台只包含直接归属或被显式收录的工作，子范围需单独进入。`workspace collect` 增加可见成员，修改会作用到同一份工作。`workspace move` 改变唯一归属。范围外的前置仍会阻塞工作。范围外的同时段提示省略标题和 ID，具名会话也不显示其具体起止时间。一个 Scope 可以有多个同时打开的会话，彼此不共用输入框，也无需为每个 Scope 启动服务。

**区分全库概览与根范围。** 未指定 `--scope` 的所有者 CLI 和 MCP 查询可查看全库工作，计划默认属于根。TUI 和 GUI 默认打开根的范围工作台。要在四端看到同一集合，用 `mcbtodo workspace head` 中的 `root` 或目录里的子范围 UUID 显式指定 `--scope`。从全库概览看到的子范围工作，须进入相应范围或先收录，才能加入根计划。没有指定范围的 MCP 还能读取完整提交日志。

## 先操作，再决定哪些事需要计划

| 目的 | 会话中的动作 | 影响 |
|---|---|---|
| 新建或完成 | `/add 核对附件`、`/done` | 立即提交。完成作用于焦点项，列出本范围能看到的解锁工作 |
| 阅读范围说明 | `/notes` | 读取当前 Scope 直接关联且自有的 Markdown 说明，显示修订和省略提示。不会自动发给 `/ask`。具名会话需 `read,notes`，详见[读取范围说明](scope-shell.md#读取范围说明) |
| 排期、设置截止日、改名 | `/time 2026-12-19T09:00 10:00`、`/due 2026-12-20`、`/clear`、`/edit 复核原型` | 默认直接提交。`/clear` 清截止日，`/unschedule` 清时段。同一时段可并行。输入 `/new` 后显式起草多项计划，`/cancel` 退出复核或草拟，保留已保存的草稿 |
| 撤销、重做 | `/undo`、`/redo` | 逐步撤销或重做当前窗口在这个范围的提交。单项可直接执行。共享计划需复核确认 |
| 调整计划 | `/plan 1`、`/toggle 2`、`/set 1 2026-12-19T09:30 10:30` | 行号从 1 开始，勾选与调整立即保存，尚未更改工作 |
| 作出决定 | `/review` 后核对差异，按界面提示确认或取消 | 草稿确认后整批提交所选行。已提交计划再次复核时展示反向差异，可整批撤回。取消不会删除已保存的草稿 |
| 跨日复盘 | `/day 2026-12-20`、`/day today` | 指定查看日期或恢复跟随今天，只改变视图 |

### 找回上一步

在桌面按 `Ctrl+H` 查看操作历史。选择一条记录会定位工作或计划，工作数据保持不变。`Ctrl+O` 后退、`Ctrl+I` 前进只用于浏览。要改变工作，在工作台按 `Ctrl+Z` 撤销，按 `Ctrl+Shift+Z` 或 `Ctrl+Y` 重做。会话中可用上表的命令。

例如，先给两项工作连续排期，再一起移到明天。第一次撤销时，核对两项都将移回今天，再确认。再次撤销时，原排期的修订号已经改变。若中间只有本窗口可核对的操作，工作台会另拟一份取消两项排期的补偿计划。核对后再提交，原计划的审批记录会保留。重做同样需要预览新草稿，只包含上次采纳的行。取消确认会保留草稿，工作保持原样。

- 当前窗口按 Scope 分别保留最近 100 步，编号只在该窗口和范围内有意义。切换范围会取消确认。本窗口确认新修改后，已撤销的分支不能继续重做。新增收件项、重新打开工作也会清除该分支。拒绝、无净变化和仅恢复其他窗口的回执会保留它。重新打开本身没有直接逆操作，不加入撤销栈。退出窗口后可凭[命令行回执](cli-review.md)或共享计划查询原提交。
- 每次执行都要核对当前范围、权限和目标修订。另一窗口改过同一工作，即使后来把标题改回去，也要重新检查。撤销创建只适用于仍可安全移除的原始工作，重做创建会分配新身份。
- 自动拟定补偿计划仅适用于本窗口可逐步核对的标题、截止日和时段。创建和依赖关系仍须通过原审批记录检查。新草稿需要 `draft`，修改选择与确认需要 `decide`。

### 让脚本、Agent 和人交接

从前面的设计范围起草一份计划。下面使用固定日期，方便分别在 19 日和 20 日核对。

```sh
id=$(mcbtodo --scope "$design" plan draft --schedule 评审原型 2026-12-19T09:00 10:00 \
    --due 发布规范 2026-12-20 --ids)
draft=$(mcbtodo --scope "$design" plan show "$id" --json)
printf '%s\n' "$draft" | jq .
```

在任一工作台勾掉第二行并把第一行改到 09:30，或者在看过上面的差异后执行下列调整。两种操作任选一次，原预览会随修改失效。

```sh
mcbtodo --scope "$design" plan revise "$id" --only 1 --time 1 2026-12-19T09:30 10:30 \
    --proof "$(printf '%s\n' "$draft" | jq -er .proof)"
reviewed=$(mcbtodo --scope "$design" plan show "$id" --json)
printf '%s\n' "$reviewed" | jq .
```

确认调整后的差异，再提交刚刚审阅的版本。不要在提交时临时取一个未读过的最新证明。

```sh
mcbtodo --scope "$design" plan apply "$id" --proof "$(printf '%s\n' "$reviewed" | jq -er .proof)"
mcbtodo --scope "$design" workbench --date 2026-12-20
applied=$(mcbtodo --scope "$design" plan show "$id" --json)
printf '%s\n' "$applied" | jq .
```

第二天应能找到昨日未完成的评审，发布仍受阻且没有被补上截止日。复核后撤回整份安排，然后完成评审，查看发布是否解锁。

```sh
mcbtodo --scope "$design" plan undo "$id" --proof "$(printf '%s\n' "$applied" | jq -er .proof)"
mcbtodo --scope "$design" done 评审原型
mcbtodo --scope "$design" next
```

[接入 MCP](mcp-daily.md) 时可用 `mcbtodo --scope "$design" mcp serve`。默认可以查询和保存新草稿。`--allow-plan-decisions` 允许修订、提交和撤回，包括连接自己起草的计划。`--allow-work-changes` 允许用 `workspace_submit` 直接增改工作、收件状态、日期、时段、前置、完成和重开，有权直接写时可以绕开计划流程。两个选项可单独或同时使用。工具参数不能扩大已授予的能力。需要独立复核的场合，不应把这些能力一起交给提案方。

**当前能力边界**见[本机会话和委托](scope-shell.md)。具名 User 还须在工作区持有相应的权限。只把受信程序接入同一操作系统账户。按对象授权、自动调度和外部结果验收仍待验证。


## 从一份草稿创建依赖图

沿用上面两个终端的临时 HOME。在一个新项目中让阅读先行，映射和地址转换可以分别推进，测试等两项都完成后再做。[项目活动期和截止日](workspace-root.md#按日期找项目)独立设置，不占用日历时间。在 TUI、GUI 范围选择或 Shell 的 `/scopes` 可查看项目日期。

```sh
os=$(mcbtodo workspace scope 'Rust OS' --project --from 2026-11-20 \
  --through 2027-03-01 --due 2027-03-01 | jq -er '.created[0]')
mcbtodo workspace scopes --on 2026-11-20
doc=$(printf '# Rust OS\n\n页表管理\n' |
  mcbtodo workspace resource put --home "$os" | jq -er '.created[0]')
mcbtodo workspace link "$os" "$doc"
basis=$(mktemp)
mcbtodo --scope "$os" notes > "$basis"
cat "$basis"
```

先核对说明和修订。若需独立 Agent 阅读，按[说明授权](mcp-daily.md#委托读取范围说明)单独开放 `scope_notes`。下方示例用 `--notes-basis` 提供上一步的原始 JSON。文件含正文，请只存入私有临时文件，用完即删。CLI 对照本次授权读取的结果，计划只存修订信息和省略情况。直接执行未带该选项的独立 CLI 命令不会继承上次进程的阅读记录。

```sh
id=$(mcbtodo --scope "$os" plan draft --notes-basis "$basis" --stdin --ids <<'JSON'
[
  {"action":"create","key":"test","title":"运行测试","requires":["@map","@translate"]},
  {"action":"create","key":"map","title":"实现映射","requires":["@read"]},
  {"action":"create","key":"translate","title":"地址转换","requires":["@read"]},
  {"action":"create","key":"read","title":"阅读 Sv39","requires":[]}
]
JSON
)
rm -f "$basis"
mcbtodo --scope "$os" plan show "$id"
mcbtodo --scope "$os" next
```

最后一行应没有工作。若由独立 User 草拟，先给它这个范围的 `read,draft`，再让它用自己的票据调用 `daily_plan_draft`，把同一数组作为 `edits`。已保存的草稿只需按编号打开，避免重复创建。`key` 是草稿内 1 至 48 个英文字母、数字、下划线或连字符，`@key` 可以引用后面的行。已有前置用本范围可见的工作 UUID。新工作归属当前范围。新建行内只填标题和前置，排期、截止等在采纳后再设。

在 TUI 按 `p` 进入计划，用 `v` 查看整份差异。也可在桌面按 `Ctrl+P`，或在独立会话里用 `/plan 1` 和 `/review`。CLI 的 `plan show` 和这些界面会在草稿没有 `issues` 时列出**选中新建行之间**的直接依赖。`@read → @map、@translate` 表示分叉，`@map → @test` 和 `@translate → @test` 表示合流。已有工作 UUID 不进入这份摘要。实际能否并行还取决于其他前置、资源和权限。

试着取消勾选第 4 行，预览会指明第 2、3 行仍依赖它。重新选回，或只保留第 2、4 行。`/set 2 实现页表映射` 可改新工作的标题，`/review` 显示最终差异。退出复核会保留草稿。

下面以 CLI 只保留第 2、4 行为例。先读差异，确认愿意采纳，再执行下一段。若已在工作台提交，跳过这两段。

```sh
draft=$(mcbtodo --scope "$os" plan show "$id" --json)
printf '%s\n' "$draft" | jq .
```

```sh
part=$(mcbtodo --scope "$os" plan revise "$id" --only 2,4 \
  --proof "$(printf '%s\n' "$draft" | jq -er .proof)" --json)
printf '%s\n' "$part" | jq .
```

确认刚刚看到的两项和依赖关系后提交。阅读是唯一就绪项。此时可先选择撤回，或继续完成阅读。

```sh
mcbtodo --scope "$os" plan apply "$id" --proof "$(printf '%s\n' "$part" | jq -er .proof)"
mcbtodo --scope "$os" next
mcbtodo --scope "$os" plan show "$id"
```

- 想撤回时，使用最后一次 `plan show` 给出的撤回命令。撤回会同时移除未被使用的新工作和本批依赖，保留历史，原编号不可复用。工作已修改、已完成、被收录或有新关联时，须重新检查实际使用情况。另一个人仅保存草稿不能锁住工作。原工作撤回后，引用它的草稿必须修订才能采纳。
- 想继续时，运行 `mcbtodo --scope "$os" done '阅读 Sv39' --ids | mcbtodo --scope "$os" show --stdin`。只保留第 2、4 行会解锁映射。若采纳全部四项，会同时解锁映射和地址转换。仅完成其中一项仍不能解锁测试。

## 冲突、断线和恢复

1. [同一个计划服务](../crates/application/src/workspace/plans.rs)解析最多 24 行、64 KiB 的创建、标题、截止日、安排或移除时间块、增删前置。完整字段见 [MCP 与 CLI 输入](mcp-daily.md)。用标题定位时必须在当前范围唯一。同一工作可一次移动多个不同原段。每个原段占一行，同一工作下的时间行必须一起选择或一起取消。整组先核对原段，再校验最终日程，采纳和撤销各更新一次工作修订。重复指定同一原段、重复勾选其他同一字段、无变化、环、错误原时段都会阻止发布。同时段工作按勾选后的最终日程计算。即使重叠超过 64 处也可并行安排。预览最多展示 64 条提示，超过时末条说明省略情况，全部变更、依赖和相关时段仍参与校验。
2. 预览绑定根、世代、Scope、计划修订、时区、工作修订、依赖身份和重叠时段。带 `basis` 的计划还核对范围和资料修订。资料变化后须重新阅读并另起草案。`proof` 只能识别所见差异。无关工作变化通常不影响决策。目标移出范围后只能查看历史差异，不能按旧预览提交。
3. 草拟和调整各自推进一次游标。采纳或撤回时，选中工作的变化、计划状态和回执同一事务落盘。重试已决定的同一动作和证明不会再次写入。新草稿丢应答先查列表，普通业务请求丢应答要沿用原身份、根、世代和范围查原请求 UUID，查不到请先核对权限和当前记录。切勿凭超时判定失败或自动重发。
4. [工作台](../crates/application/src/workspace/views.rs)按游标返回最终变化行、移除编号与变化计划摘要。桌面端额外请求当前范围的日历记录和直接关系，包括已完成项。依赖增删刷新两端，部分解锁也刷新后续的待完成数。归属变化时重新核对可见范围。目录有变化时单独替换目录。跨日、窗口淘汰、重启后有缺口时重读当前视图。换范围或时区从完整视图开始。路径相同却换了根或世代时，旧会话拒绝继续写。需要每笔事件时使用[持久日志](workspace-resident.md#两种追赶语义)。

### 改过前置项还能撤回吗

比如计划让「发布」依赖「评审」。即使依赖编号没变，只要其中一项改名后又改回，修订号就已经变化。

- **采纳前**，旧证明失效。用 `plan show` 重新审阅，确认差异后可以用新证明采纳。
- **采纳后**，撤回要核对所选依赖的两端修订，核对新增关系的编号，或确认删掉的依赖仍不存在。同批改名、新建按整批提交后的修订核对。任一端后来改过，刷新证明也不能撤回原计划。可另拟一份增删依赖的补偿计划。
- **升级旧库**时，缺少任一端采纳时修订的旧记录仍可查看，已提交的决定可以重放。无法核对的旧记录需要另拟计划，不能自动撤回。

[单根离线备份与换机](migration.md)可保留工作、历史和草稿。重复规则、提醒、专注、工作流和旧库导入仍在单根路径之外。旧 Markdown 编辑器与工作流功能尚有独立入口，SQLite 模式不会同时写旧库。

## 如何复验

从仓库根目录运行 `cargo xtask verify` 和 `cargo xtask smoke resident`。`cargo xtask smoke shell` 另验项目创建、说明、权限、跨端审阅、完成、恢复和重新授权。`cargo xtask smoke tui` 驱动伪终端，[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行) 在隔离的 X 显示中操作真实窗口。`cargo xtask smoke mcp --codex /usr/bin/codex` 额外用本机 Codex 的 app-server 验证工具接口，不发模型请求。仅检查 stdio 可以省略 `--codex`。性能对照见[工作台测量](#工作台测量)。

## 工作台测量

2026-12-19，本机 Linux AArch64，Rust stable 1.100.1，release 构建。`cargo xtask bench workspace-board --samples 12` 在 Btrfs 临时目录上每种规模跑 12 轮，同库依次起草三行、查看、放弃一行、一次采纳两行、切日、撤回。选中两行都改同一项。下表为各阶段独立中位数，单位毫秒。首屏和增量包含各自查询及 JSON 编码，在每个样本中先相加再取中位数。其余列为进程内 Runtime 调用壁钟时间，不含窗口绘制。

| 工作数 | 无变化 | 起草 | 预览 | 调整 | 提交 | 增量含编码 | 全量含编码 | 切日重查 | 撤回 |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 32 | 0.136 | 8.142 | 0.177 | 7.984 | 8.997 | 0.169 | 0.293 | 0.201 | 8.153 |
| 2,048 | 0.120 | 8.175 | 0.198 | 8.964 | 8.833 | 0.199 | 3.430 | 1.488 | 8.454 |

原实现每次把已有计划摘要全发一遍，第 1 到第 12 轮的增量从 760 B 增到 1,917 B。改为合并同计划的最后一次变化、只发送变化摘要后，同样的轮次为 760 至 762 B。2,048 项全量中位数约 637 KB。重叠检查只查时间块索引。工作台全量再按 Scope 筛选，客户端收到行变化仍要合并和排序。客户端同时保有旧视图时还可能复制行。全链路尚未达到只按变化量计算。

另用 `cargo run --release --locked -p mcbtodo-xtask -- bench workspace-board --mcp --samples 20`，常驻 256 项，每轮先由 CLI 改一项。全量与增量的请求中位数分别为 5.654 和 0.509 毫秒，紧凑的 `structuredContent` 为 79,549 和 646 B。耗时含传输、客户端解析及结果核对，排除启动与 CLI 写入。字节不含 RPC 外层及重复文本。测试是合成数据，不能外推到大型真实工作区或不同设备。

当前耗时主要在持久写入，尤其是每次勾选都写共享草稿。下一项值得验证的是把多次本地选择作为一次明确的草稿修订发出，比较协作可见性、关闭窗口时的未保存操作和写入次数。先保留可见且可恢复的每次修改。
