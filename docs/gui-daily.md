# 在桌面上安排和完成工作

Linux 桌面与 `mcb` 共用[默认工作区和 Daemon](daily-loop.md#准备默认工作区)。桌面程序在独立的 GPUI 工作区构建。使用最新 stable Rust，在仓库根目录运行。

```sh
cargo build --locked --workspace --bin mcb --bin mcbtodo-daemon
cargo build --locked --manifest-path gui/Cargo.toml
```

初始化并启动同一版服务后，用 `cargo run --locked --manifest-path gui/Cargo.toml` 打开今日工作台。向这条命令追加 `-- --review` 直接看昨日未完成工作，`-- --date 2026-12-18` 固定观察日，`-- --agenda --timezone Asia/Shanghai` 以指定时区查看六周日历。

界面使用中文，优先用 Noto Sans CJK SC 和 Maple Mono NF CN，缺少时回退到系统字体。强调色沿用终端的设置。

<a id="try-the-daily-loop-in-an-empty-workspace"></a>

## 第一次打开，从两项工作开始

1. 按 A 或点击「新建」，输入“设计草稿”，Enter 保存。首次使用会准备默认项目和任务。要归入已有任务，填写任务标题或 UUID。新建项没安排时间时，按 F8 也能找到。
2. 在“设计草稿”上按 F，输入“发布说明”，Enter 保存。新工作要等草稿完成。Esc 回到原工作。多个前置可在 A 的「前置工作项」中用逗号分开。重名或标题含逗号时用 UUID。
3. 按 D 设截止，如 `2026-12-20`。Ctrl+D 或「清空」后保存可移除截止。重设精确截止会丢掉原来的时分。
4. 按 S 新增时段。开始填 `2026-12-18 13:00`，Tab 切换，结束填 `14:00`。Enter 查看预览，再按 Enter 保存。冲突只作提醒，保存时服务重查。Ctrl+E 返回修改，Esc 放弃。
5. 按 M 移动这段安排。多个时段时，可在「工作项」里用方向键和 Enter 选择，或点具体时段旁的「移动」。分钟和小时按钮同时移动两端，截止和其他时段不变。
6. 按 X 确认完成。点回执中的“发布说明”或按 U 打开第一项新解锁工作。Ctrl+L 收起回执。仍受阻时，点「查看前置」或依次按 g、d。

临时想到的事先按 C 输入，Enter 保存。按 I 打开收件箱，选中一条，按 Enter 看「转为工作项」，再按 Enter 确认。转入后从待整理列表移除。

表单里用 Tab 和 Shift+Tab 切换字段，q、g 等按键可以正常输入。跨午夜要写完整的结束日期和时间，夏令时重复小时用带偏移的 RFC 3339。编辑和预览按工作区时区，`--timezone` 只改日历显示。

<a id="arrange-the-day-with-another-person-or-an-agent"></a>

## 和 Agent 一起审阅计划

下图里，“整理评审结论”昨天没做完，今天又没有排期，因而出现在待处理栏。它的前置条件已满足，也出现在可执行栏。两栏高亮的是同一项工作。右侧时间轴仍显示已保存的安排。

![桌面工作台三栏及底部待审阅的 MCP 草稿](images/workbench.png)

按 W 看工作台。Tab 切换非空栏目，j/k 上下移动。待处理和可执行可以同时出现一项工作，「同一工作」会高亮，实线边框标记当前时段。时间轴只显示已保存的日历，草稿不占位。窄窗口用标签页切换。

按 P 打开草稿。下图只选了前两行，第三行“发送评审报告”的截止日期会保持原样。检查选中计数和前后值，再进入核对步骤。

![审阅计划窗口中三项改动选用两项，跳过修改第三项截止日](images/review-plan.png)

两张图均取自 0.2.3 桌面预览的[隔离演练](../gui/check-plan.sh)，内容为脚本创建的示例数据。

| 要做什么 | 操作 |
| --- | --- |
| 找 [Agent](mcp-daily.md) 或另一窗口的草稿 | P 打开最近计划，←/→ 切换。工作台每隔几秒检查新计划 |
| 自己拟一份 | 从工作按 Z，输入起止时间并按 Enter。在计划里按 A 按标题或 UUID 追加时段 |
| 改内容 | 空格或勾选框选择。E 修改时间、移动目标、标题或截止。简短时间沿用建议日期。移除时段或修改依赖只能选或跳过 |
| 发布 | Enter 只复核选中行，PgUp/PgDn 翻看。重叠可保留，先排除阻止提交的问题。**Ctrl+Enter** 或最终确认按钮整批提交 |
| 反悔 | P 找到已发布计划，U 核对反向差异，Ctrl+Enter 整批撤回。未选中的行不受影响 |

勾选和调整会立即更新共享草稿。Esc 离开不会丢掉已保存的调整。确认期间另一客户端改了草稿或文档时，返回审阅面板按 R 重查，重新选择。收不到回执时先查计划状态和日历。详见[共享计划规则](day-plans.md)。

<a id="resume-work-the-following-day"></a>

## 第二天继续

按 V 或 F6 打开「继续」，每项工作只列一次，可能同时显示[已过期、昨日未完成、未排期](resume.md)。h/l 换日，T 回到今天。跟随今天时过午夜自动换日，编辑中会等对话框关闭。手动选日后保持固定，按 T 恢复跟随。

- M 移动昨天结束的最后一段，沿用当地开始钟点和持续时间。遇到重复或缺失的本地时刻需要手动输入。S 保留昨天另加一段，D 单独改截止。
- E 改标题，N 取消选中时段，O 重开已完成或取消的工作。重开可能再次阻塞后继。
- B 增加直接前置，Shift+B 移除。关系图中先选左侧卡片可预填 UUID。核对从前置指向当前工作的箭头，服务会拒绝成环的改动。
- 计划外按 Ctrl+Z 看单项撤回，Enter 确认，Esc 取消。最近一次修改可能来自其他窗口。重启后仍能撤回，历史事件和外部效果保留。

<a id="find-what-is-blocking-an-item"></a>

## 从日程追到前置工作

| 操作 | 默认键位 |
| --- | --- |
| 日程、工作项、关系图 | F7、F8、F9 |
| 选行、首尾、换月 | j/k 或方向键、Home/End、PgUp/PgDn |
| 从当前工作打开图 | Enter、F9 或双击工作项 |
| 切前置和后继，跟随选中的关系 | h/l 或左右键，Enter。有多个相邻项时 j/k 选择 |
| 跳到第一项前置或后继 | 依次按 g、d 或 g、r |
| 退一步、刷新、退出 | Esc 或 Ctrl+O、R 或 F5、Q |
| 启动、暂停或继续[专注计时](focus-reports.md)，停止计时 | Ctrl+T、Ctrl+Shift+T |

图中箭头从前置指向后继。**修改作用于中心卡片**，点任一侧的卡片可把它移到中心。详情先显示两侧各四项。窄窗口中当前项在标题栏。取消的前置仍会阻塞，实际解锁以[完成回执](complete-pipelines.md)为准。

<a id="data-and-limitations"></a>

## 数据范围和刷新

- 工作台先读一天，离开后再加载六周概览。「本期未排时间块」只针对当前窗口。关系图显示选中时段或窗口内第一段。日历事件、活动期和 Task 的发生项没有 WorkUnit 依赖图。
- 日历按 UUID、类型和具体时段定位。原时段消失后，可能落在同日同类的其他时段。取消安排后工作清单会保留原 UUID。编辑前核对选中项。
- 详情与[终端](tui-daily.md)共用客户端，可能和概览短暂不同步。每两秒检查计时器与变更标记。失去监听覆盖时按 R 重查。刷新失败会保留上次内容并显示错误。
- 单项草稿只在内存中，自动刷新保留最初修订。确认过期时关闭表单并重查。遇到未知结果先按[恢复指南](recovery-daily.md)核实。
- 桌面新草稿从时间块开始，其他类型的计划行可由 CLI 和 MCP 起草。当前窗口不提供批量完成和拖拽改期。

<a id="repeat-the-linux-window-check"></a>

## Linux 窗口复测

从源码根目录运行，需要 Xvfb、xdotool、ImageMagick 7，编辑类检查另需 xclip 和 jq。以下假定使用默认构建目录，若自定义过则把对应二进制目录加入 PATH。

```sh
cargo test --locked --manifest-path gui/Cargo.toml
cargo clippy --locked --manifest-path gui/Cargo.toml --all-targets -- -D warnings
PATH="$PWD/target/debug:$PWD/gui/target/debug:$PATH" bash gui/smoke-x11.sh
PATH="$PWD/target/debug:$PWD/gui/target/debug:$PATH" bash gui/smoke-x11.sh --edit
PATH="$PWD/target/debug:$PWD/gui/target/debug:$PATH" bash gui/smoke-x11.sh --resume
PATH="$PWD/target/debug:$PWD/gui/target/debug:$PATH" bash gui/smoke-x11.sh --plan
```

[窗口脚本](../gui/smoke-x11.sh)启动独立 X 服务、临时 HOME 和 Daemon。默认窗口 1200 × 780。脚本检查像素差异和 CLI 状态，文字和选中位置仍要看打印目录下的截图。

| 场景 | 核查内容和截图 |
| --- | --- |
| 浏览 | Rust OS 夹具中，从“实现 Sv39 页表映射”走到“实现地址转换”。比对键鼠打开的关系图、返回日程和逆序批量完成。`after-batch.png` 应显示两项完成，按 R 后一致 |
| [编辑](../gui/check-edits.sh) | 中文粘贴、依赖、设与清截止、双时段调整、并发过期、解锁和转入。看 `conflict.png`、`stale.png`、`unlocked.png` |
| [跨日](../gui/check-resume.sh) | 移动、取消、重启后撤回、改名、关系、重开、外部编辑和旧确认。看 `review.png`、`carry.png`、`undo.png`、`dependency.png`、`reblocked.png`、`stale-rename.png`、`stale-undo.png` 及 480 × 570 的 `narrow-review.png` |
| [计划](../gui/check-plan.sh) | MCP 三行草稿调时、跳过截止、重启后撤回、桌面追加、并发改动和时间轴恢复。看 `agent-draft.png`、`narrow-confirm.png`、`conflict.png`、`partial.png`、`confirm.png`、`committed.png`、`restore.png`、`outdated.png` |
