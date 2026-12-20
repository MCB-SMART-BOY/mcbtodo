# 用终端安排一天

当前 Linux 开发树在全新账户的交互终端运行 `mcbtodo` 或 `mcbtodo tui` 时，先显示将要创建的目录。输入 `y` 才建库，直接回车退出。已经有 SQLite 库时会直接打开，所有者可按需[启动后台服务](../deploy/systemd/README.md)。已有 0.3.1 库请先[离线升级](migration.md#升级旧-sqlite-工作区)。

## 单根 SQLite 工作区（开发版）

运行 `mcbtodo tui` 打开今日工作台。先看顶端的日期和范围。按 `1` 看待处理，`2` 看可执行，`3` 看时间轴。工作可以同时出现在清单和时间轴，`↔` 标出同一项。上下键或 `j`、`k` 选行，Tab 切换视图。宽窗口右侧显示详情，窄窗口只显示当前视图，按 F4 查看详情，Esc 返回。按 `?` 查键位，`q` 退出。

### 从新建到第二天继续

1. 按 `a`，输入“校对报告”，按 Enter 添加。按 `e` 可改名。已有内容会选中，直接输入替换，按方向键后可局部修改。
2. 按 `t`，输入 `09:00 10:00`，按 Enter 排在屏幕所示日期。按 `m` 输入 `11:00 12:00` 移动同一时段。按 `n` 直接取消安排，工作仍保留。
3. 按 `d` 输入 `YYYY-MM-DD` 设截止日，输入 `-` 清除。移动时间不会挪动截止日。
4. 按 PgDn 看后一天，PgUp 看前一天，`g` 回到今天。按 `1` 查找“昨日未完”“逾期”“未排期”和“受阻”。选中昨日未完的报告，按 `m` 输入 `09:00 10:00` 移到当前查看的日期。也可以输入 `2026-12-20T09:00 10:00` 指定日期。
5. 按 Enter 查依赖。按 `x` 直接完成可执行工作并查看解锁反馈。按 `u` 撤回本次会话在当前范围的最近一次提交。若为计划，先核对整批撤回差异。已被他人修改的目标可能无法撤回。

无冲突的单项操作直接生效。编辑中可按 Esc 取消。时段重叠时显示差异，核对后按 `y` 接受，或按 Esc 返回共享草稿调整。连接断开时可以保留未发送的输入，按 F5 重新连接，先核对上次提交是否成功。重连不会自动重发。

### 共同安排一天

按 `c` 进入独立会话，或直接运行 `mcbtodo tui --chat`。按 Ctrl+S 选择范围，Esc 返回。设置 `MCB_SESSION` 可按独立 User 进入，输入 `/whoami` 核对范围和权限。详见 [Scope Shell](scope-shell.md)。

- 按 `z` 或在会话发送 `/new` 开始起草。用 `/time 09:00 10:00`、`/due 2026-12-20` 等追加变更，`/cancel` 退出起草。工作台的单项快捷键始终直接操作当前工作。
- 在工作台按 `p`，或在会话按 Ctrl+P，打开[共享计划](workspace-desk.md)。用 `[` 和 `]` 换计划，空格勾选或跳过，`e` 修订选中行，`v` 查看全部差异。
- 按 Enter 只复核勾选项，`y` 统一提交，Esc 取消确认。已提交的计划中按 `u` 会先显示整批撤回的差异，再按 `y` 撤回。

## Markdown 工作区

以下页面和按键只适用于 Markdown 工作区。

先[启动默认工作区服务](daily-loop.md#准备默认工作区)。以下按默认键位操作。按 `?` 看帮助，空格看常用动作，F4 看当前项能做什么，F5 打开命令面板。以 `:` 开头的命令输入后按 Enter。输入 `:settings` 后按 F2，可按模式和视图[自定义单键或多键序列](settings.md#自定义键位)。

| 现在想做什么 | 启动命令 | 窗口已打开时 |
| --- | --- | --- |
| 对照待处理、可执行和时间轴 | `mcbtodo tui --workbench` | `:workbench` 或空格再按 w |
| 找昨天留下的事 | `mcbtodo tui --review` | `:review` 或空格再按 b |
| 看依赖或记下新工作 | `mcbtodo tui` | `:graph` 或 `:add 标题` |

<a id="arrange-a-day-with-an-agent"></a>

### 在工作台挑选计划

Tab 和 Shift+Tab 换栏，方向键或 j/k 选行，`[` 和 `]` 换日。↔ 标记同一工作的其他位置，! 标记阻塞。窄窗口可能只显示当前栏。Enter 在关系图打开选中工作。

1. 按 p 找到[共享计划](day-plans.md)，或从主界面输入 `:plan`。r 刷新，Enter 打开。标题中的 ! 提示冲突或问题，长差异用 PgUp 和 PgDn 阅读。
2. 空格勾选或跳过，e 改时间、截止或标题。输入 `10:00 10:45` 沿用建议日期，前面加 `YYYY-MM-DD` 可以跨日。改动会立即保存到共享草稿。
3. 按 `+` 从工作台追加。s 新增时段，m 移动，n 移除，d 设截止或填 `clear` 清除。移动和移除针对选中时段或待处理中的昨日末段。在工作台直接按这些键可新起草。
4. Enter 只检查选中行。重叠可以保留，阻止提交的问题须处理。Esc 返回，y 一次提交全部选中行。按 b 回看结果。要整批撤回，打开已发布计划，按 u 检查反向差异，再按 y。
5. 如果有人同时修改，按 r 重读，跳过过期行再复核。回执丢失时先核对计划和工作台。工作台的 a 新增、x 完成各自单独确认，不加入草稿。

<a id="from-an-empty-vault-to-the-next-piece-of-work"></a>

### 从空库开始，完成后跳到下一项

在主界面依次操作。单项编辑看到确认页后按 y 保存，Esc 取消，支持修改的确认页可按 Backspace 返回输入。

1. 输入 `:add 设计草稿`。首次保存后自动创建默认项目与任务，关系图选中新工作。
2. 输入 `:after 发布说明`。新工作依赖“设计草稿”。在它上面按 Enter 查看前置。
3. 选中“设计草稿”，按 s，输入 `09:00 10:00`。核对日期、偏移和忙碌冲突后保存，日视图选中新时段。
4. 输入 `:due 2026-12-21`，再输入 `:move 11:00 12:00`。截止保持不变。`:due --clear` 只清除截止。
5. 输入 `:done`。保存后看到“发布说明”被解锁。Enter 跳到第一项，Esc 回日视图。

| 日常命令 | 对选中工作的影响 |
| --- | --- |
| `:inbox 标题`、`:inbox`、`:file` | 收下一条笔记、查看待整理笔记、转为工作。标题为 file 时在日常视图用 `:capture file` |
| `:schedule`、`:move`、`:unschedule` | 追加、移动、删除时段。多个时段时先在 Day 或 Agenda 选中具体一段 |
| `:edit 新标题` | 改名。主界面的裸 `:edit` 或 e 会打开源文件编辑器 |
| `:depend 前置`、`:undepend 前置` | 增删直接前置，核对箭头和两个 UUID。同名时填 UUID |
| `:reopen` | 重开已完成或取消的工作，后继可能再次受阻 |
| `:undo` | 查看可撤回的最近一次单项操作。重启后仍可用，历史和外部效果保留 |

编辑使用工作区时区，`--timezone` 改变日历显示。跨午夜填 `YYYY-MM-DD HH:MM YYYY-MM-DD HH:MM`，重复小时填两端带偏移的 RFC 3339。忙碌冲突只提醒，提交时重新检查。单项草稿保留打开时的修订。过期后关闭表单、刷新，再打开核对。

<a id="returning-the-next-day"></a>

### 第二天继续

`:today` 跟随工作区今天，跨日等打开的草稿关闭。`:date 2026-12-18` 或启动参数 `--date 2026-12-18` 固定日期。进入 `:review` 后，每项工作只占一行，可能同时符合[多种原因](resume.md)。

- m 把昨天结束的最后一段移到所选日期。s 另加一段，保留昨天。d 改截止，e 改标题，x 完成。
- Enter 从清单进入关系图。r 重查清单，尽可能保留选中 UUID。拒绝后刷新不会自动重发写入。

<a id="inspect-work-dependencies"></a>

### 查看依赖

在 Day、Agenda、Outline 或 Graph 输入 `:why`，也可在 Graph 选中工作按 Enter。h/l 切前置和后继，j/k 选相邻工作，Home/End 跳到首尾，Enter 跟随，Esc 逐层退回。按 s 可为尚未结束的相邻工作排期。窗口不足 90 列或正文不足 7 行时每次只看一侧。

✓ 表示完成。! 标出的未完成前置排在前面，取消的前置也会阻塞。相邻工作仍可能受其他前置阻塞，是否真正解锁看[完成回执](complete-pipelines.md)。关系面板核对完整的分页结果，刷新时丢弃旧回复，可能与概览短暂不同步。显式选择的外部 Vault 使用本地校验快照。日常编辑需要默认服务。

### 管理原生 WorkItem

输入 `:tasks` 或 `:projects`，用 1、2、3 切列表、树和看板，i 看详情，Tab 换焦点。n 快速创建，p 编辑属性，c 完成，o 重开，u 查看本会话可撤回的变更。

在这两个视图，裸 `:capture` 和 `:undo` 与 `:work-item capture`、`:work-item undo` 同义。在日常视图，前者收进收件箱，后者查单项撤回。查看[工作区和直接编辑](workitems.md)，或[跨类型搜索和批改](workitem-query.md)。

<a id="replay-the-daily-flow"></a>

## 复测

在 Linux 源码根目录运行 `cargo xtask smoke tui`。[Rust 驱动](../xtask/src/journeys/tui.rs)使用真实伪终端、临时 HOME 和独立服务。SQLite 演练覆盖首次启动、单项编辑、跨日安排、完成与撤回、冲突确认、断线重连、独立主体和范围内共享计划。另有 Markdown 的日常编辑、第二天整理和计划审阅。按键后通过 CLI 核实持久结果。

<a id="try-external-completion-with-isolated-data"></a>

<details>
<summary>在第二个终端完成工作，验证关系图自动刷新</summary>

在仓库根目录启动独立实例，记下打印的临时路径。

```sh
(
  set -eu
  home="$(mktemp -d)"
  export HOME="$home"
  export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share" XDG_CACHE_HOME="$HOME/.cache" XDG_STATE_HOME="$HOME/.local/state"
  echo "Use this HOME in the other terminal  $HOME"
  mcbtodo init
  cp -R tests/fixtures/vault/projects "$HOME/.mcbtodo/vault/"
  mcbtodo serve &
  daemon=$!
  trap 'kill "$daemon" 2>/dev/null || true' EXIT
  for attempt in 1 2 3 4 5; do
    if mcbtodo next >/dev/null 2>&1; then break; fi
    sleep 1
  done
  mcbtodo next >/dev/null
  mcbtodo tui --date 2026-11-25
)
```

在 `:graph` 选中“实现 Sv39 页表映射”，按 Enter，再按 l 和 Enter，看到“实现地址转换”还有一个前置。第二个终端把 `home` 换成刚才打印的路径，按依赖逆序提交两项。

```sh
home=/path/to/temporary/home
printf '%s\n' '实现地址转换' '实现 Sv39 页表映射' | \
    HOME="$home" XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" \
    XDG_CACHE_HOME="$home/.cache" XDG_STATE_HOME="$home/.local/state" mcbtodo done --stdin
```

面板仍选中“实现地址转换”，显示 Done 和 No blockers，前置也为已完成。两项都在批内，不会作为新解锁结果返回。演练结束后退出 TUI，临时目录保留供检查。

</details>
