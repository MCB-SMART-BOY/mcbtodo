# 第二天从哪一项开始

在 Linux 默认工作区运行同版本的 `mcbtodo-daemon`。新库先执行 `mcb init`，核对工作区时区。[从空库开始](daily-loop.md)介绍收集、安排与完成。早晨先看 `mcb review`，再用 `mcb why 标题` 查阻塞，用 `mcb next` 选现在能做的工作。

想同时看三个结果可用 [今日工作台](day-plans.md)。Agent 草稿或多项改期用 `mcb plan`，撤回按已提交的一批执行。本文的 `mcb undo` 仍针对单项编辑。

## 用两天的例子试一遍

下列命令会写入当前库。请在空的试用工作区执行。日期可替换为实际的昨天和今天。

```sh
mcb add 整理评审结论
mcb add 核对会议记录
mcb add 发送报告 --after 整理评审结论
mcb due 整理评审结论 2026-12-17
mcb schedule 整理评审结论 2026-12-17T09:30 10:45
mcb schedule 核对会议记录 2026-12-17T13:00 14:00
mcb review --date 2026-12-18
```

结果应有三行。整理评审结论同时过期、昨日未完成、未排期。核对会议记录符合后两项。发送报告虽然没有时段，仍在等待整理评审结论。按过期、昨日未完成、其余未排期排序，每个 UUID 只占一行。

| 标记 | 按工作区时区，在所选日期查看当前文档 |
| --- | --- |
| 已过期 | 截止的本地日期早于所选日。当天早些时候到期的工作不算跨日过期 |
| 昨日未完成 | 至少一个时段最后占用的瞬间在昨天。恰好在零点结束算昨天，跨至今天零点之后的时段不算。展示符合条件的最后一段 |
| 未排期 | 今天和以后均没有时段。即使今天的时段已经结束，仍视为当天有安排 |

已完成、已取消的工作退出清单。受阻工作仍保留，方便先处理前置。选择过去日期会用当前状态重新判断，无法据此回放历史状态。分页时沿用响应的日期和版本。脚本可用 `mcb review --ids | mcb show --stdin`，需要判断原因时用 `mcb review --json`。

```sh
mcb edit 整理评审结论 整理决议
mcb move 整理决议 2026-12-18T09:30 10:45 --preview
mcb move 整理决议 2026-12-18T09:30 10:45
mcb unschedule 整理决议
mcb undo 整理决议 --preview
mcb undo 整理决议
mcb depend 发送报告 核对会议记录
mcb why 发送报告
mcb undepend 发送报告 核对会议记录
mcb done 整理决议
mcb reopen 整理决议
mcb why 发送报告
```

- 只想保留昨天的记录并追加今天的时段，用 `schedule`。移动用 `move`，取消单段用 `unschedule`。三者均保留截止日，改截止用 `due`。同一项有多段时用 `--from 2026-12-17T09:30`，起点相同再补 `--until 10:45`。有重名就用 UUID。
- `edit` 只改标题，正文留给 Markdown 编辑器。`depend 目标 前置` 添加直接前置，`undepend` 解除。拒绝自身依赖和环。已关闭的目标需要先重开。
- 本例完成整理决议会解锁发送报告。重开将已完成或已取消的工作转回待办，仍未完成的后继可能重新受阻。已经完成的后继不会被连带改写。

## 同一套业务，四个入口

[终端](tui-daily.md)用 `mcb tui --review` 或 `:review`，[桌面](gui-daily.md)用 `mcbtodo-gui --review` 或 V。两端均可用 M 移动昨天的末段，S 追加，D 调整截止。终端按小写键。跟随今天时跨午夜更新，正在编辑的草稿保留原目标。显式 `--date` 固定观察日。终端按 Esc 再用 `:today`，桌面按 T，可恢复跟随今天。预览重叠只作提示，提交时重新核对。

[Agent](mcp-daily.md)通过 `mcb mcp serve` 查询、试排或提交原有提案。需要直接修改工作时，只在受信任的连接上显式加 `--allow-daily-writes`。连接可以直接写入，完成工作可能触发已配置的自动化。不要把自然语言中的“先问我”当权限隔离。

## 我刚才点错了

每项工作保留最近一次可撤回的单项修改或单项完成。终端用 `:undo`，桌面用 Ctrl-Z 预览。CLI 的 `undo 目标` 直接执行。脚本可先取 `undo 目标 --preview --json`，提交时带 `--revision` 和 `--proof` 绑定这次预览。Agent 必须提供两者。撤回会恢复原文档，重新检查依赖，保留历史事件。不会撤销已送达通知、已触发的流程、创建、收件箱分流或批量完成。没有多步重做。

Daemon 在本机私有状态目录 `~/.mcbtodo/state/daily-undo/` 留存每项的一份原文，重启后仍可用。请像保护 Vault 一样保护该目录。外部编辑改变目标内容后，旧确认或旧撤回会被拒绝。请刷新，检查正文与关系，再选择操作。结果不确定时先核对实际状态。撤回记录在发布文档前准备，发布失败可能使该项上一条撤回不可用。此记录不随 Vault 跨机同步。

## 复测

将同版本的 mcb、Daemon 和 GUI 加入 PATH。以下脚本用独立工作区。跨日脚本在 Linux 隔离进程内推进实时时钟，使用 cc、tmux、Xvfb、xdotool、ImageMagick 和 jq。窗口脚本另需 xclip。按输出路径检查截图。

```sh
bash scripts/smoke-midnight.sh
bash crates/tui/smoke-daily.sh --resume
bash gui/smoke-x11.sh --resume
bun scripts/mcp-daily.mjs "$(dirname "$(command -v mcb)")" /usr/bin/codex
```

最后一条的 Codex 路径可省略。传入时验证真实客户端的工具发现和调用，不调用模型。
