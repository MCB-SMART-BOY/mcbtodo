# 今天在一个 Scope 中工作

Linux 开发树。使用所有者运行下方演练。具名 User 的授权和范围约束见 [Scope Shell](scope-shell.md)。CLI、终端、桌面与 MCP 共享同一个 SQLite 根。开会时可以用桌面查看今天，回到终端修改一项，交给另一个客户端拟定下午的计划。切换入口后仍能找到同一份计划。计划保存在工作区，输入框和对话留在当前客户端。

## 从空库开始

使用同一份源码构建 [CLI 和 Daemon](../examples/README.md) 及可选的 [GPUI 桌面](gui-daily.md)。命令示例假定程序都在 PATH 内。练习请选新的空目录。前一个开发契约和已发布的 Markdown 库都不会自动转换。保留原件，不要把试验库覆盖到现有目录。

在第一个终端准备一个隔离的 HOME，把第一行输出的路径也用于第二个终端。Daemon 保持运行。

```sh
demo=$(mktemp -d)
printf '%s\n' "$demo"
export HOME="$demo" XDG_CONFIG_HOME="$demo/config"
mcb workspace init 工作室
mcbtodo-daemon
```

在第二个终端将第一行的示例路径换成上一步的输出。这里用 jq 从回执里读出 Scope 身份。

```sh
demo=/tmp/示例目录
export HOME="$demo" XDG_CONFIG_HOME="$demo/config"
mcb add 回顾本周
design=$(mcb workspace scope 产品设计 | jq -er '.created[0]')
mcb workspace scopes
mcb --scope "$design" add 评审原型
mcb --scope "$design" add 发布规范 --after 评审原型
mcb --scope "$design" why 发布规范
mcb --scope "$design" tui --chat
```

也可以运行 `mcbtodo-gui --scope "$design" --chat`，或省略 `--chat` 从工作台开始。所有者的日常 CLI 允许服务离线时独占打开根。TUI、GUI 和 MCP 需要常驻 Daemon。已连接后写入中断，客户端不会改走离线路径重交。

## 三个页面和一个操作环境

- **工作台**把待处理、可执行和时间轴放在一起。同一项可同时出现。待处理收集过期、昨天遗留、未排期和工作台内受阻的工作。只有实际占用当天时段的工作才上时间轴。截止日不占时长。收件项先用 `mcb inbox` 整理归档。
- **会话**是独立页面。工作台按 `c` 进入，`Ctrl+L` 直达，`Esc` 或 `Ctrl+B` 返回。输入“下一步”查看至多五项可做的工作。`/why` 解释焦点项的前置。普通文字只记入当前客户端，最近 100 条消息随进程退出丢弃。只有 `/ask` 把显式问题交给选中的本机程序。输入 `/agent local` 回到纯本地交互。
- **共享计划**可用 `Ctrl+P` 打开。草稿、选择、修改、采纳和撤回按计划身份共享。机器换了接入方式也能继续审阅。计划来源只说明从哪个入口起草。
- **切换范围**在工作台按 `s`，或在会话按 `Ctrl+S`。也可以输入 `/scopes` 和 `/scope 2`。编号只对当前目录顺序有效。脚本请用 UUID。切换会保留各范围的本地消息、未发送内容、所选日期、焦点和计划，取消待确认动作。重返时重新读取工作区。

根 Scope 也能打开自己的会话。以下介绍所有者的视图。具名会话只看到直接归属绑定范围的工作。所有者的范围工作台只包含直接归属或被显式收录的工作，子范围需单独进入。`workspace collect` 增加可见成员，修改会作用到同一份工作。`workspace move` 改变唯一归属。范围外的前置仍会阻塞工作。范围外的占用只提示时段，省略标题和 ID。一个 Scope 可以有多个同时打开的会话，彼此不共用输入框，也无需为每个 Scope 启动服务。

**区分全库概览与根范围。** 未指定 `--scope` 的所有者 CLI 和 MCP 查询可查看全库工作，计划默认属于根。TUI 和 GUI 默认打开根的范围工作台。要在四端看到同一集合，用 `mcb workspace head` 中的 `root` 或目录里的子范围 UUID 显式指定 `--scope`。从全库概览看到的子范围工作，须进入相应范围或先收录，才能加入根计划。没有指定范围的 MCP 还能读取完整提交日志。

## 先操作，再决定哪些事需要计划

| 目的 | 会话中的动作 | 影响 |
|---|---|---|
| 新建或完成 | `/add 核对附件`、`/done` | 立即提交。完成作用于焦点项，列出本范围能看到的解锁工作 |
| 排期、设置截止日、改名 | `/time 2026-12-19T09:00 10:00`、`/due 2026-12-20`、`/clear`、`/edit 复核原型` | 在当前草稿追加一行。`/clear` 清截止日。`/new` 可先取消选中旧计划 |
| 调整计划 | `/plan 1`、`/toggle 2`、`/set 1 2026-12-19T09:30 10:30` | 行号从 1 开始，勾选与调整立即保存，尚未更改工作 |
| 作出决定 | `/review` 后核对差异，按界面提示确认或取消 | 草稿确认后整批提交所选行。已提交计划再次复核时展示反向差异，可整批撤回。取消不会删除已保存的草稿 |
| 跨日复盘 | `/day 2026-12-20`、`/day today` | 指定查看日期或恢复跟随今天，只改变视图 |

### 让脚本、Agent 和人交接

从前面的设计范围起草一份计划。下面使用固定日期，方便分别在 19 日和 20 日核对。

```sh
id=$(mcb --scope "$design" plan draft --schedule 评审原型 2026-12-19T09:00 10:00 \
    --due 发布规范 2026-12-20 --ids)
draft=$(mcb --scope "$design" plan show "$id" --json)
printf '%s\n' "$draft" | jq .
```

在任一工作台勾掉第二行并把第一行改到 09:30，或者在看过上面的差异后执行下列调整。两种操作任选一次，原预览会随修改失效。

```sh
mcb --scope "$design" plan revise "$id" --only 1 --time 1 2026-12-19T09:30 10:30 \
    --proof "$(printf '%s\n' "$draft" | jq -er .proof)"
reviewed=$(mcb --scope "$design" plan show "$id" --json)
printf '%s\n' "$reviewed" | jq .
```

确认调整后的差异，再提交刚刚审阅的版本。不要在提交时临时取一个未读过的最新证明。

```sh
mcb --scope "$design" plan apply "$id" --proof "$(printf '%s\n' "$reviewed" | jq -er .proof)"
mcb --scope "$design" workbench --date 2026-12-20
applied=$(mcb --scope "$design" plan show "$id" --json)
printf '%s\n' "$applied" | jq .
```

第二天应能找到昨日未完成的评审，发布仍受阻且没有被补上截止日。复核后撤回整份安排，然后完成评审，查看发布是否解锁。

```sh
mcb --scope "$design" plan undo "$id" --proof "$(printf '%s\n' "$applied" | jq -er .proof)"
mcb --scope "$design" done 评审原型
mcb --scope "$design" next
```

[接入 MCP](mcp-daily.md) 时可用 `mcb --scope "$design" mcp serve`。默认可以查询和保存新草稿。`--allow-plan-decisions` 允许修订、提交和撤回，包括连接自己起草的计划。`--allow-work-changes` 允许用 `workspace_submit` 直接增改工作、收件状态、日期、时段、前置、完成和重开，有权直接写时可以绕开计划流程。两个选项可单独或同时使用。工具参数不能扩大已授予的能力。需要独立复核的场合，不应把这些能力一起交给提案方。

**当前能力边界**见[本机会话和委托](scope-shell.md)。具名 User 还须在工作区持有相应的权限。只把受信程序接入同一操作系统账户。按对象授权、自动调度和外部结果验收仍待验证。

## 冲突、断线和恢复

1. [同一个计划服务](../crates/application/src/workspace/plans.rs)解析最多 24 行、64 KiB 的标题、截止日、安排或移除时间块、增删前置。完整字段见 [MCP 与 CLI 输入](mcp-daily.md)。标题在当前范围须唯一。勾选同一字段两次、无变化、环、错误原时段都会阻止发布。时段冲突按勾选后的最终日程检查，允许知情提交，超过 64 处须缩小选择。
2. 预览绑定根、世代、Scope、计划修订、时区、目标修订、依赖身份和重叠时段。`proof` 只能识别所见差异。无关工作变化通常不影响决策。目标移出范围后只能查看历史差异，不能按旧预览提交。撤回前重新检查已提交的工作修订和边身份。后来又改过同一工作，即使只改标题，也可能需要另拟补偿计划。
3. 草拟和调整各自推进一次游标。采纳或撤回时，选中工作的变化、计划状态和回执同一事务落盘。重试已决定的同一动作和证明不会再次写入。新草稿丢应答先查列表，普通业务请求丢应答按原请求 UUID 查回执或原样重试。不要凭超时推断失败。
4. [工作台](../crates/application/src/workspace/views.rs)按游标返回最终变化行、移除编号与变化计划摘要。目录有变化时单独替换目录。跨日、窗口淘汰、重启后有缺口时重读当前视图。换范围或时区从完整视图开始。路径相同却换了根或世代时，旧会话拒绝继续写。需要每笔事件时使用[持久日志](workspace-resident.md#两种追赶语义)。

重复规则、提醒、专注、工作流、正式备份和旧库导入仍在单根路径之外。旧 Markdown 编辑器与工作流功能尚有独立入口，SQLite 模式不会同时写旧库。

## 如何复验

从仓库根目录运行 `cargo xtask verify` 和 `cargo xtask smoke resident`。`cargo xtask smoke tui` 驱动伪终端，`cargo xtask smoke gui` 在隔离的 X 显示中操作真实窗口。`cargo xtask smoke mcp --codex /usr/bin/codex` 额外用本机 Codex 的 app-server 验证工具接口，不发模型请求。仅检查 stdio 可以省略 `--codex`。性能对照见[工作台测量](#工作台测量)。

## 工作台测量

2026-12-19，本机 Linux AArch64，Rust stable 1.100.1，release 构建。`cargo xtask bench workspace-board --samples 12` 在 Btrfs 临时目录上每种规模跑 12 轮，同库依次起草三行、查看、放弃一行、一次采纳两行、切日、撤回。选中两行都改同一项。下表为各阶段独立中位数，单位毫秒。首屏和增量包含各自查询及 JSON 编码，在每个样本中先相加再取中位数。其余列为进程内 Runtime 调用壁钟时间，不含窗口绘制。

| 工作数 | 无变化 | 起草 | 预览 | 调整 | 提交 | 增量含编码 | 全量含编码 | 切日重查 | 撤回 |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 32 | 0.136 | 8.142 | 0.177 | 7.984 | 8.997 | 0.169 | 0.293 | 0.201 | 8.153 |
| 2,048 | 0.120 | 8.175 | 0.198 | 8.964 | 8.833 | 0.199 | 3.430 | 1.488 | 8.454 |

原实现每次把已有计划摘要全发一遍，第 1 到第 12 轮的增量从 760 B 增到 1,917 B。改为合并同计划的最后一次变化、只发送变化摘要后，同样的轮次为 760 至 762 B。2,048 项全量中位数约 637 KB。重叠检查只查时间块索引。工作台全量再按 Scope 筛选，客户端收到行变化仍要合并和排序。客户端同时保有旧视图时还可能复制行。全链路尚未达到只按变化量计算。

另用 `cargo run --release --locked -p mcbtodo-xtask -- bench workspace-board --mcp --samples 20`，常驻 256 项，每轮先由 CLI 改一项。全量与增量的请求中位数分别为 5.654 和 0.509 毫秒，紧凑的 `structuredContent` 为 79,549 和 646 B。耗时含传输、客户端解析及结果核对，排除启动与 CLI 写入。字节不含 RPC 外层及重复文本。测试是合成数据，不能外推到大型真实工作区或不同设备。

当前耗时主要在持久写入，尤其是每次勾选都写共享草稿。下一项值得验证的是把多次本地选择作为一次明确的草稿修订发出，比较协作可见性、关闭窗口时的未保存操作和写入次数。先保留可见且可恢复的每次修改。
