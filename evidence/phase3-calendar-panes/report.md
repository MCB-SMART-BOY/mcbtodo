# #58 日历分栏验收

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes)。当前复测见[工程手册](../../docs/engineering.md)。

验收日期为 2026-11-29（Asia/Shanghai）。路线图 §12.2 和 Chief 的 Phase 3 验收说明是本切片的范围依据。

| 提交 | 用途 |
| --- | --- |
| `b443fb7c57bba84f43102fc2653f03488eef0730` | 指定本地基线 |
| `9807ee31da14891c3bf653b2ae629c2b1b37d403` | Gemini 原切片，保留原提交，由指定基线派生 |
| `4dd4a684829b890f6de85a75f0bafcd9f35a8241` | 已验收 #57 Modal 候选，含公共键位与命令入口 |
| `4a1bb5fba8fbf59aa131110acc4c650ac4b84ccf` | 本次运行的干净源码，位于本地 `MCB-SMART-BOY/phase3-calendar-on-modal` |

`ctx_b77718239923` 可在 #57 候选上 `git cherry-pick 4a1bb5fba8fbf59aa131110acc4c650ac4b84ccf`。验收产物随独立的证据提交归档。源码差异可用 `git diff --stat 4dd4a68 4a1bb5f` 查看，保留本地提交。

## 实现与合流点

- `calendar.rs`、`render/schedule.rs`、`screen_model.rs` 和 `screen_data.rs` 提供日期栏、月历、当天议程、可选 Scope 栏和按需详情。当天议程从同一 Month 投影筛选，为定时、全天、任务与期限、进行中条目提供分组。
- `mod.rs` 保有日期、下钻来源、精确 occurrence 与详情视口。Month 和其 Agenda 之间往返保留同日条目。显式切换日／周／月以选中的日期为锚，即使日期范围议程中选了另一天的条目。详情用精确 occurrence 匹配，显示来源 UUID。宽窄布局共用该状态和回退栈。
- `command.rs`、`registry.rs`、`keymap/modal.rs`、`screen_model/shortcuts.rs` 提供公共入口。`calendar.open` 默认 `Enter`，命令为 `:calendar open`。`calendar.pane` 默认 `Tab`／`Shift+Tab`，命令为 `:calendar pane`。两者共用命令描述符与 Palette 资格判断。`date.today` 在日历作用域默认为 `t`，日期栏和底部提示取当前键位。
- `render.rs`、`review.rs`、`theme.rs` 和 `session.rs` 提供必要的渲染分派、详情视口、焦点边框以及启动时的本地今天日期。业务投影沿用既有的 Workspace 和 Daemon 路径。Phase 3 Task／Project 面板由原任务合流。

## 复跑与退出码

在上述源码 SHA 的干净工作树运行。脚本通过 `uv` 创建独立合成 Vault，会话全程使用真实 PTY。Daemon 路径为临时 HOME 的默认 Vault，另设私有 `XDG_RUNTIME_DIR` 并用 `calendar --daemon --date 2026-12-01 --json` 探测服务。固定样本验证跨月，若复跑当天已变化，脚本增加一个当日的合成事件来验证 Today。

```sh
git switch --detach 4a1bb5fba8fbf59aa131110acc4c650ac4b84ccf
git status --porcelain
cargo build --locked -p mcbtodo -p mcbtodo-daemon
cargo xtask agent validate
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
cargo xtask check
out=$(mktemp -d /tmp/mcbtodo-calendar-replay.XXXXXX)
uv run --no-project evidence/phase3-calendar-panes/verify_calendar_panes_pty.py . target/debug "$out"
sha256sum target/debug/mcbtodo target/debug/mcbtodo-daemon
```

| 检查 | 退出码 | 结果 |
| --- | --- | --- |
| CLI 和 Daemon 构建 | 0 | 两个二进制 |
| Agent registry 校验 | 0 | 通过 |
| 示例 Vault 校验 | 0 | 通过 |
| `cargo xtask check` | 0 | fmt、Clippy 和 Workspace；844 项测试通过，其中 TUI 225 项 |
| 真实 PTY 回放 | 0 | 独立 Vault 和隔离 Daemon 各 6 个会话，均以 `q` 退出且退出码为 0 |

提交前检查 `git diff --check`。逐项原始日志见本目录的 `*.log` 和 [`exit-codes.txt`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes/exit-codes.txt)。二进制 SHA-256 及逐会话退出码见 [`pty-summary.json`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes/pty-summary.json)。

## 会话与帧

- **100×30，默认、高对比、NO_COLOR。** `hhhh` 从 11 月 29 日移动到 25 日，`Space u d` → `Space u w` → `Space u m` 保持 25 日，`t` 返回 29 日。实际帧可见 Unicode 标题、定时与未定时条目分组、`>[29*]` 三重状态以及分开的 `>25*` 与 `[29*]`。单色会话未发出 ANSI 颜色 SGR，仍使用强调修饰符。 [`daemon_home_100x30_no_color_selected_vs_today.txt`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes/frames/daemon_home_100x30_no_color_selected_vs_today.txt)
- **跨月及 #49。** `l` 从 11 月 30 日进入 12 月 1 日，`Enter j Enter` 打开第二条“跨月里程碑 Review”。详情可见日期、原始跨度和 UUID `40000000-0000-4000-8000-000000000059`。`Space Esc` 回详情，关闭后 `Enter` 重新打开同一条目。返回 Month 后 `Tab` 恢复这条记录。复验 Week → Day → Agenda 和直接 Agenda 的返回。范围议程中 `Space Esc Esc Esc` 依次关闭菜单、清选区、回 Month。 [`standalone_agenda_after_tab_100x30.txt`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes/frames/standalone_agenda_after_tab_100x30.txt) · [`daemon_range_after_menu_esc_100x30.txt`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes/frames/daemon_range_after_menu_esc_100x30.txt)
- **110×52 → 28×6 → 110×52，NO_COLOR。** 初始宽屏同时提供 Scope、月历与当天议程。第二个条目的详情在缩窄后继续显示同一日期与标题，放宽后显示原 UUID 和 `Esc Agenda`。两次 `Esc` 分别回到原条目与 12 月 1 日的 Month，条目焦点仍可见。 [`daemon_dynamic_110x52_detail_after.txt`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes/frames/daemon_dynamic_110x52_detail_after.txt) · [`daemon_dynamic_110x52_month_after_esc.txt`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes/frames/daemon_dynamic_110x52_month_after_esc.txt)
- **28×6，NO_COLOR。** `l Enter j Enter` 从跨月日期进入第二条详情，两次 `Esc` 逐层回到 Month，额外的根视图 `Esc` 后 `q` 正常退出。 [`standalone_narrow_28x6_detail.txt`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-calendar-panes/frames/standalone_narrow_28x6_detail.txt)

[`frames/`](frames/) 收录 60 个解码后的终端帧，归档文本省去行末填充空格。每个会话的原始 PTY 字节流在 [`transcripts/`](transcripts/) 的 `*.vt.gz`。同名 JSON 记录 CLI 参数、输入、窗口变化、帧断言、输出字节偏移和退出码。

## 异步投影接入边界

本次源码 SHA 在同步 Calendar 投影上验收。`86a262c2f3eb3aab4285ea2eba9ece011adf9c82` 合入后，需要复验 `State::calendar_entries`、`State::agenda`、`screen_data::ViewRows::Agenda` 与 `ScreenModel::project` 的边界。用独立 Daemon 设置慢响应和乱序回包，在等待中移动日期、切换日／周／月、Enter／Tab 并缩放。核对旧日期的数据不会填充新日期的 Month 议程，完成前的状态与错误可见，重开详情仍绑定相同的 occurrence，Esc 仍回到原条目与来源。该验证由异步投影候选负责。
