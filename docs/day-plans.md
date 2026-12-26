# 和 Agent 一起安排一天

在单根 SQLite 工作区，请先看[范围、会话与共享计划](workspace-desk.md)。下文的交互按键和文件恢复流程针对 Markdown 工作区。两种存储共用 CLI 计划入口，支持的动作以各自手册为准。

在[默认工作区](daily-loop.md#准备默认工作区)，你可以自己决定先做什么，也可以让 Agent 提议几种调整，再逐行挑选。CLI、终端、桌面和 MCP 共用同一账户、同一本机工作区里的草稿，重启后仍能接着看。

## 先判断今天该处理什么

运行 `mcbtodo workbench`、`mcbtodo tui --workbench` 或按桌面上的 W。加 `--date 2026-12-18` 可以换一天看，依据仍是当前工作状态。

| 区域 | 看什么 | 怎样决定 |
| --- | --- | --- |
| 待处理 | 逾期、昨日未完成、未排期。也会列出受阻的工作 | 同一项可能有几个原因。[查昨天的记录](resume.md)，决定是否延后截止 |
| 可执行 | 直接前置已满足。有截止日的排在前面，同日按标题和 UUID 排序 | 找出能让后续工作继续的前置，先给它留时间 |
| 时间轴 | 当天事件、时段、截止等条目 | 区分截止提醒和实际占用。草稿不会占用时间 |

一项工作可能同时出现在三栏，也可能占几个时段。终端用 ↔ 标记，桌面高亮同一 UUID。移动时请选中原来那一段。要数工作项，用 `mcbtodo workbench --ids` 取去重后的编号。`--json` 提供同一次观察下的三栏和修订。大库只看一小部分时可用 `review`、`next`、`today` 或 `show`。

## 先审阅，后发布

可以把这段话交给通过 [MCP 默认连接](mcp-daily.md)访问工作区的 Agent。

> 看今天的工作台。把昨天没做完的评审结论移到上午，下午留一小时核对会议记录。给报告建议一个截止日。保留其他安排，列出冲突和仍受阻的工作。只保存一份草稿，告诉我计划编号。

| 入口 | 看差异、勾选或调整 | 提交和撤回 |
| --- | --- | --- |
| [桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md) | W 到工作台，P 打开计划，左右键切换，空格勾选，E 编辑。Z 新起草，计划中 A 追加 | Enter 复核选中行，Ctrl+Enter 提交。P、U 看反向差异，Ctrl+Enter 撤回 |
| [终端](tui-daily.md) | 工作台按 p 选计划，Enter 查看，空格勾选，e 调整，+ 追加。r 刷新 | Enter 复核后按 y 提交，u 复核后按 y 撤回 |
| 命令行 | `mcbtodo plan list`、`show`、`revise` | `apply` 或 `undo`，带刚核对过的 `--proof` |

**勾选和调整会保存到共享草稿。** Esc 只退出确认，工作文档不变。提交仅处理勾选行。跳过的行留在记录里，想采用时另拟草稿。已提交计划只能整批撤回。来源标记记录操作入口，不能用来证明操作者身份。

### 在 CLI 重放三行草稿

先在空的试用库创建三项工作，故意把前两项排在重叠的时段。以下分段执行，需要 jq。

```sh
mcbtodo add 整理评审结论
mcbtodo add 核对会议记录
mcbtodo add 发送报告 --after 整理评审结论
id=$(mcbtodo plan draft --schedule 整理评审结论 2026-12-18T09:30 10:30 \
                   --schedule 核对会议记录 2026-12-18T10:00 11:00 \
                   --due 发送报告 2026-12-19 --ids)
draft=$(mcbtodo plan show "$id" --json)
printf '%s\n' "$draft" | jq .
```

检查重叠的半小时。保留前两行，把第二项推迟到 10:30，暂不设报告截止日。行号从 1 开始，`--time` 可以重复。

```sh
mcbtodo plan revise "$id" --proof "$(printf '%s\n' "$draft" | jq -er .proof)" \
    --only 1,2 --time 2 2026-12-18T10:30 11:30
revised=$(mcbtodo plan show "$id" --json)
printf '%s\n' "$revised" | jq .
```

确认两段首尾相接、第三行未选中后，提交刚看过的版本。换用临时重读的最新凭据会绕过这次检查。

```sh
mcbtodo plan apply "$id" --proof "$(printf '%s\n' "$revised" | jq -er .proof)"
mcbtodo workbench --date 2026-12-18
applied=$(mcbtodo plan show "$id" --json)
printf '%s\n' "$applied" | jq .
```

想恢复演练前的日程，可核对已发布计划后执行撤回。三项工作本身仍在。

```sh
mcbtodo plan undo "$id" --proof "$(printf '%s\n' "$applied" | jq -er .proof)"
```

计划可以调整 1 至 24 行已有工作。示例用 `--schedule` **新增**时段。要移动原时段，选中工作台中的原时段，或用 `mcbtodo plan draft --stdin` 传 [JSON 数组](mcp-daily.md#共同安排一天)，`action` 填 `move`，`original` 从 `mcbtodo show 目标 --json` 的 `data.blocks[].when` 原样复制。`plan revise` 加 `--proof` 和 `--stdin` 可替换全部行，默认全选。新建、完成、重开和触发工作流单独操作。

## 怎么判断是否还能提交

- **同一时段可以并行安排。** 预览会腾出移走的时段，也列出选中行之间的重叠。提示数量有限，超过 64 处仍可提交。预览后新增同时段工作会使旧凭据失效。
- **依赖成环、同一段改两次、重复的目标时段、工作已改变或整批没有实际变化**会阻止提交。跳过某行后要重看整份计划，例如两行一起反转依赖方向合法，单选一行可能成环。
- 两个窗口同时确认时，只有一个能成功。退出码 4 或提示过期时，重新查看计划，去掉过期行或按最新内容重拟。工作区时区改变后，重新安排涉及新增或移动时段的行。
- 撤回要核对这批工作发布后的原文。任一待恢复的文档内容已变化，就无法整批撤回。保留新内容并另拟修正。撤回不会收回已发出的通知。
- 增删依赖时，提交和撤回的预览都会核对修改前后的前置文档。若只改了前置文档，旧证明失效，可重新审阅后确认。Markdown 用文件内容摘要识别修订，逐字节改回原文后摘要也会恢复。

## 中断与边界

退出码 7 表示结果未知。先查 `mcbtodo plan list`、`mcbtodo plan show` 和时间轴，再按[恢复指南](recovery-daily.md)处理。列表按修改时间显示最近 50 份，知道 UUID 仍可查看更早的计划。

本机 `~/.mcbtodo/state/day-plans/` 按路径和 Vault 身份保存计划和用于撤回的文档原文。历史不会自动清理。换机使用[工作区备份](migration.md)，恢复后重新预览。单独复制 Vault 会遗漏计划。

服务把同一工作的多行合成一份文档。提交和撤回各有一次持久化决定。决定前中断没有业务改动，决定后重启会继续原决定，前提是本机私有记录匹配。恢复前协作读取会拒绝半批内容，外部编辑器仍能看到文件逐一替换。详见[批次发布](vault-plans.md)。

## 复测

```sh
cargo xtask smoke daily
cargo xtask smoke mcp
cargo xtask smoke tui
cargo test --locked -p mcbtodo-vault reviewed::
cargo test --locked -p mcbtodo-vault publication::tests::
```

[中断试验](../crates/vault/src/persistence/plan/publication/tests.rs)在发布或撤回期间退出子进程，检验恢复、暂存件丢失和第三方修改。原先的[系统调用拦截实验](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/scripts/smoke-plan-recovery.sh)另有 CLI 退出码检查。两组覆盖范围有差异。文件决议和订阅更新见[批次发布](vault-plans.md)。

真实窗口操作见[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)。
