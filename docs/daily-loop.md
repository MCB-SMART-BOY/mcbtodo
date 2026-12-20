# 从空库到下一项可执行工作

本页说明 Markdown 路径的日常工作台。Linux 上的单根 SQLite 工作区见[常驻服务与日常命令](workspace-resident.md)和[空库示例](../examples/README.md)。

用两项工作试一次完整流程。先写交付说明，写完才能提交复核。你会看到安排时间、设置截止日和解除阻塞分别改变了什么。

## 准备默认工作区

在 Linux 上使用同一份 `mcbtodo` 启动命令行和服务。第一次运行 `mcbtodo init`，检查它打印的配置和 Vault 路径。默认时区是 UTC。要按北京时间排期，在启动服务前把 `~/.config/mcbtodo/config.toml` 中的 `timezone` 设为 `"Asia/Shanghai"`。

如果尚未启动服务，在一个终端运行 `mcbtodo serve`，在同一账户的另一个终端运行 `mcbtodo next`。空库没有输出也是成功。日常命令会写入这个账户的默认 Vault。想先用独立数据练习，可从[示例副本](../examples/README.md)开始。

## 先走一遍

### 1. 创建工作，检查先后顺序

```sh
mcbtodo add 编写交付说明
mcbtodo add 提交复核 --after 编写交付说明
mcbtodo why 提交复核
```

第一项显示 `[ready]`，第二项显示 `[blocked]`。`why` 会列出还没完成的直接前置。多次使用 `--after` 可以指定多个前置，必须全部满足。

### 2. 安排一个上午，再把它推迟半小时

以下用固定日期，方便在不同日期复现。想安排自己的工作，可把日期换成实际工作日。

```sh
mcbtodo due 编写交付说明 2026-12-20
mcbtodo schedule 编写交付说明 2026-12-18T09:00 10:00 --preview
```

先核对预览中的日期、时区偏移和冲突。**去掉 `--preview` 就会保存，即使有时间冲突。** 预览不会占位，服务保存时会重新计算重叠。首尾相接允许，移动时排除原时段，同一工作的其他时段及忙碌的重复事件、全天事件仍会参与检查。

```sh
mcbtodo schedule 编写交付说明 2026-12-18T09:00 10:00
mcbtodo move 编写交付说明 2026-12-18T09:30 10:30 --preview
mcbtodo move 编写交付说明 2026-12-18T09:30 10:30
mcbtodo today --date 2026-12-18
mcbtodo show 编写交付说明
```

18 日只留下 09:30–10:30 这一段。截止日仍是 20 日。只设置截止的工作不会占用忙碌时间，完成或取消的工作不能再排期。未排期的工作可以在 `mcbtodo next` 或 `mcbtodo review` 找到。

### 3. 完成并转到下一项

```sh
mcbtodo done 编写交付说明 --ids | mcbtodo show --stdin
mcbtodo next
```

管道只显示本次解锁的“提交复核”。重复完成同一项不会再次报告解锁。想保留完成事件编号，用 [`done --json`](complete-pipelines.md) 代替这次管道提交。

### 4. 先记下来，稍后再决定

```sh
mcbtodo inbox 核对术语
mcbtodo inbox
mcbtodo inbox file 核对术语
mcbtodo inbox --ids
```

转入前，这条笔记只在收件箱里。转入后会保留正文、标签和来源关联，并从待整理列表消失。要记录字面标题 `file`，用 `mcbtodo inbox -- file`。

## 编辑的承诺和边界

| 情况 | 操作 |
| --- | --- |
| 同名、纯数字标题或脚本调用 | 用 UUID。新建时可用 `mcbtodo add 标题 --ids` 直接取回编号。以连字符开头的标题放在 `--` 后 |
| 想指定已有父任务 | 用 `mcbtodo add 标题 --to 任务`。省略时首次创建“个人 / 日常”层级。日常命令操作 WorkUnit。原生 WorkItem 另见[跨类型查询与编辑](workitem-query.md) |
| 同一项有几段时间 | 用 `mcbtodo move 工作 2026-12-18T14:30 15:30 --from 2026-12-18T09:30 --until 10:30`。旧起点唯一时可省略 `--until`。重合且起止完全相同的两段不能自动区分 |
| 要取消时间或截止 | `mcbtodo unschedule 工作` 移除一段，`mcbtodo due 工作 --clear` 清除截止。用日期覆盖精确截止会丢掉原来的时分 |
| 跨午夜或遇到夏令时重复小时 | 跨午夜写完整的结束日期和时间。重复小时用带偏移的 RFC 3339。编辑按工作区时区解释，客户端的 `--timezone` 只改变显示 |
| 预览后有人改过文件 | 先刷新。脚本用 `show --json` 的 `data.item.id` 和 `data.revision`，提交时显式传 UUID 和 `--revision`。两次 CLI 调用不会自动关联 |
| 转入收件箱笔记时中断 | 先查来源与目标。工作和来源链接分两步发布。仅当内容仍匹配时，用来源 UUID 重试转入以补齐关联。有分歧时保留两边原文 |
| 没有收到提交结果 | 先用 `show`、`inbox` 或 `plan show` 核实。详见[错误码与恢复](recovery-daily.md) |

接下来可以[处理昨天留下的工作](resume.md)、[和 Agent 一起排期](day-plans.md)，或切换到[终端](tui-daily.md)和[桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)。

## 验收记录

<details>
<summary>2026-12-18 · Linux ARM64 开发工作区的历史检查与限制</summary>

以下范围和计数对应当次检查。当前版本的撤回与多项调整见[单项撤回](resume.md#我刚才点错了)和[共享计划](day-plans.md)。

1. [应用测试](../crates/application/tests/daily_edit.rs)覆盖空库、多个消费者读回、分页重排、过期拒绝、预览后新增冲突和转入中断。按时间移动后再读整天和分页，避免按 UUID 或旧位置拼接结果。
2. [打包验收](../xtask/src/smoke.rs)实际启动 CLI 与服务，核对空库创建、截止、排期、移动、完成、收件箱和重启后状态。另跑两个前置汇合的例子。先试排再提交，阻塞数保持 2。逐个完成后变为 1、0。另起空库反向批量提交三项，只报告批外的最终后继。参见[批量完成](done-batch.md)。
3. [tmux 终端脚本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/crates/tui/smoke-daily.sh)及 [X11 窗口脚本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/gui/smoke-x11.sh)实际操作客户端。在预览期间从 CLI 改同一文档，确认被拒绝。桌面还验证一个工作两个时段，试移到另一块上会提示冲突，退回调整后能继续。完成后可跳入新解锁工作。分别按终端和桌面指南复跑。
4. 主工作区 `cargo xtask check` 通过 1027 项、忽略 14 项。关闭默认特性通过 970 项、忽略 5 项。独立 GUI 通过 8 项。几组测试有重叠。macOS ARM64、Windows x64、Linux x64 做了部分包跨目标编译检查，未实机运行。

采用隔离工作区与构造数据。桌面验证为 Xvfb 上真实 GPUI 窗口和中文剪贴板输入，尚未验收原生 Wayland、输入法候选、休眠恢复和连续多日使用。终端编辑提交仍同步等待。多项联合移动、撤销、多人独占资源预约都在这次验收范围之外。见[工作台取舍](workspace-decisions.md)和[蓝图差距](blueprint-review.md)。

</details>
