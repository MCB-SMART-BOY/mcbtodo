# Phase 3 任务与项目工作区

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-pane-workspace)。当前复测见[工程手册](../../docs/engineering.md)。

入口使用默认键位。从日历按 `Space u s` 进入 Tasks，或按 `Space u p` 进入 Projects，各 3 键。`1`、`2`、`3` 各用 1 键切到 List、Tree、Board。`Enter` 打开对象详情，`Esc` 回到来源面板及选中的 UUID。

| 实测步骤 | 按键及结果 |
| --- | --- |
| 独立待办 | `n`、输入标题、`Enter`，2 个动作键。新任务无项目或父任务，List 自动选中它。 |
| 安排截止日期 | `p Tab Tab Tab`、输入 `2026-11-30`、`Enter`，5 个动作键。保留原 UUID 和其他属性。 |
| 完成与撤销 | `c` 用 1 键完成，连按只留下第一次写入。`u Enter` 用 2 键撤销。`u Esc` 取消后源文件字节一致。 |
| 并发修订 | 打开属性或 Undo 后，从另一个 CLI 修改估时。提交使用打开时观察的 revision。Undo 显示修订冲突，属性表单保留草稿。两条路径的源文件都与外部写入后的文件字节一致。 |
| 项目拆分与计划 | `Space c p` 打开项目表单，输入标题后按三次 `Enter` 保存。Projects 的 Tree 用 `f` 限定项目，再用 `n` 加根任务及两级子任务。`:work-item add-dependency <UUID>` 添加前置项。阻塞状态可见于 Inspector。计划表单接受包含偏移的 RFC 3339 起止时间。 |
| Board 与焦点 | 用 `]` 将 Todo 移到 In progress，Board 跟随同一 UUID。List、Tree、Board 各选不同任务，Inspector 检查各自的 UUID。`Esc` 返回来源。 |
| 项目滚动与缩放 | 同一项目增加 46 个子任务。Tree 的末端条目在 110×52、28×6 和恢复宽屏时均可选中。脚本对比缩放前后的宽屏可见条目。 |
| 后台查询 | 隔离 Daemon 在等待测试期间暂停。TUI 仍可打开和关闭 Palette、切换面板、发出替代查询。Daemon 恢复后显示最新 Saved View 的 1 条结果。 |

动作键数不含标题、日期、UUID 等文本输入。Undo 限本次会话内最近 32 项支持逆向操作的修改，详细范围见使用说明。此回放覆盖 §18 Case 1 到完成和本会话撤销，以及 Case 2 到计划时间。完成历史由单独候选接入。原生任务的专注计时与实验产物关联尚未纳入这两条回放。后台查询测试是交互可用性抽查，§18 性能目标需要独立基准。

## 复跑

```sh
cargo build --locked -p mcbtodo -p mcbtodo-daemon
bash evidence/phase3-pane-workspace/replay.sh
cargo xtask agent validate
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
cargo xtask check
```

回放用私有 tmux socket 创建真实 PTY，使用全新的临时 Vault 和 HOME。本地与隔离 Daemon 各复跑默认样式、高对比及 `NO_COLOR=1`。输出目录保存源码 SHA、工作树状态、二进制摘要、退出码、按键时间戳、终端帧及写入校验数据。回放结束会打印此目录。
