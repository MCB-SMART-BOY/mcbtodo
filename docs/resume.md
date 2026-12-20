# 第二天从哪一项开始

早晨先运行 `mcbtodo review` 找回需要处理的工作，再用 `mcbtodo why 标题` 查阻塞。只想直接选一项开工，用 `mcbtodo next`。想同时看到今天的会议和空档，用[工作台](day-plans.md)。

## 用两天的例子试一遍

下面会写入[默认工作区](daily-loop.md#准备默认工作区)。在空的试用库运行，固定 17 日为昨天、18 日为今天。

```sh
mcbtodo add 整理评审结论
mcbtodo add 核对会议记录
mcbtodo add 发送报告 --after 整理评审结论
mcbtodo due 整理评审结论 2026-12-17
mcbtodo schedule 整理评审结论 2026-12-17T09:30 10:45
mcbtodo schedule 核对会议记录 2026-12-17T13:00 14:00
mcbtodo review --date 2026-12-18
```

| 工作 | 18 日能看到的标记 | 可以怎样处理 |
| --- | --- | --- |
| 整理评审结论 | `overdue`、`yesterday`、`unscheduled` | 先决定是否延后截止，再安排今天的时段 |
| 核对会议记录 | `yesterday`、`unscheduled` | 保留昨日记录，另加一段，或直接移动旧时段 |
| 发送报告 | `unscheduled`、`[blocked]` | 先做“整理评审结论” |

同一 UUID 只占一行，先列逾期，再列昨日未完成，最后列其余未排期。完成或取消的工作退出清单。日期按工作区时区计算，选过去的某一天会用**当前文档**重新判断。

- **过期**指截止的本地日期早于观察日。今天早些时候到期的工作还不算跨日过期。
- **昨日未完成**看时段最后占用的瞬间。恰好在零点结束算昨天，跨过零点还在进行的时段算今天。多段符合条件时显示最后一段。
- **未排期**指今天和以后都没有时段。今天已经结束的时段也算当天有安排。

### 调整时段和依赖

```sh
mcbtodo edit 整理评审结论 整理决议
mcbtodo move 整理决议 2026-12-18T09:30 10:45 --preview
mcbtodo move 整理决议 2026-12-18T09:30 10:45
mcbtodo depend 发送报告 核对会议记录
mcbtodo why 发送报告
mcbtodo undepend 发送报告 核对会议记录
mcbtodo done 整理决议
mcbtodo reopen 整理决议
mcbtodo why 发送报告
```

`edit` 只改标题，正文和 UUID 保持原样。`move` 替换旧时段，要保留原记录则用 `schedule`，两者都不改截止日。多段时用 [`--from` 和 `--until`](daily-loop.md#编辑的承诺和边界) 指定原时段。

`depend 目标 前置` 新增直接前置，`undepend` 移除它。自身依赖和环会被拒绝。完成“整理决议”会解锁“发送报告”。重新打开已完成或已取消的前置会让未完成的后继再次受阻，已完成的后继保持原状态。

## 同一套业务，四个入口

| 入口 | 找到昨天的工作 | 重新安排 |
| --- | --- | --- |
| CLI | `mcbtodo review --json` 看原因，`mcbtodo review --ids \| mcbtodo show --stdin` 看详情 | `move` 移动、`schedule` 追加、`due` 调整截止 |
| [终端](tui-daily.md) | `mcbtodo tui --review` 或 `:review` | `m` 移动昨日末段，`s` 追加，`d` 改截止 |
| [桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md) | `mcbtodo-desktop --review` 或 V | M 移动、S 追加、D 改截止 |
| [Agent](mcp-daily.md) | `daily_review` 和 `daily_why` | 用 `daily_plan_draft` 留一份待审草稿 |

终端和桌面默认跟随今天，打开的编辑草稿会等到关闭后再跨日。`--date` 固定观察日。恢复跟随时，终端按 Esc 后输入 `:today`，桌面按 T。

## 我刚才点错了

单项工作可以撤回最近一次符合条件的编辑或完成。先检查预览，特别是其他客户端也可能刚改过这项工作。

```sh
mcbtodo unschedule 整理决议
mcbtodo undo 整理决议 --preview
```

核对将恢复的旧时段后，运行 `mcbtodo undo 整理决议` **直接执行**。如需严格绑定刚看过的内容，读取 `mcbtodo undo 整理决议 --preview --json` 的 `id`、`revision`、`undo.proof`，分别作为目标、`--revision` 和 `--proof` 提交。

撤回恢复原文并重新检查依赖。历史事件、已送达的提醒和已触发的流程仍会保留。创建、收件箱转入和批量完成不支持单项撤回。共享计划按[整批撤回](day-plans.md#先审阅后发布)。

撤回材料含原文，保存在本机 `~/.mcbtodo/state/daily-undo/`，重启后仍可用，跨机复制 Vault 不会带上它。每项只保留一份。交互完成在决议后保存新记录，决议前中断仍可撤回上次编辑。其他普通编辑在发布前保存，发布失败可能使旧记录不可用。外部修改导致撤回被拒绝时，先刷新并核对新内容。

## 复测

```sh
cargo test --locked -p mcbtodo-tui --lib midnight
cargo xtask smoke tui
cargo xtask smoke mcp
```

TUI 测试用指定日期检查跟随今天、固定日期和编辑中的状态。交互演练另测重排、重开和重启后的撤回。这里没有改变存活进程的系统时钟，旧的[跨午夜时钟实验](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/scripts/smoke-midnight.sh)保留在对应提交。最后一条可加 `--codex /usr/bin/codex` 验证客户端的工具发现和调用。

真实窗口操作见[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)。
