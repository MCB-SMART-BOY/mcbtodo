# 事项 25 大型 Vault 的 Month IPC 验收

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month)。当前复测见[工程手册](../../docs/engineering.md)。

2026 年 11 月 25 日，Linux AArch64，Rust 1.100.0，tmux 3.8，`Asia/Shanghai`，PTY 100×30。基线为 `a429008d03c11e425aaf3b9b6039a5a93baa5244`。事项 15 附件的生成器按内容摘要校验后生成 33,465 份 Markdown，含 10,000 Task、22,500 WorkUnit、125 Project 和 840 CalendarEvent。基线、候选各用独立临时 HOME 和该 Vault 的副本。运行前校验源文件，停止服务后校验了副本和源文件的全部清单摘要。

## 根因及修复

Month 请求完整的自然月。`query_calendar` 从一个已验证快照计算整个窗口，按应用投影顺序返回 `Vec<CalendarItem>`。基线连接层把整组行序列化到一个 `Calendar` 帧。两个基线月份的 JSON 分别需要 99,735 和 66,250 字节，编码器在写任何响应字节之前按 65,536 字节上限拒绝。这条错误通过共享客户端到达 TUI，显示 `Calendar error`。使用 9 个重复事件构造的 socket 回归在改协议前也稳定命中同一错误。[先失败的实际回归日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month/evidence/regression-red.log)

v1 加入显式 `calendar_stream` 请求。服务端复用原日期窗校验和投影，每个请求加载一次 Vault，连接层用已有 `write_rows` 逐帧发送完整且有序的行。共享客户端用已有 `read_rows` 组装 `calendar_chunk`，在 `more=false` 时交付 `Response::Calendar`。TUI 沿用原有完整结果、窗口缓存、刷新和错误显示。无分页 token，后续查询使用新快照。单行超限返回明确错误，EOF、错误响应、帧错误或超时均丢弃已接收部分。原请求的单帧 JSON 和超限错误保留。新版客户端仅在首帧收到旧 Daemon 确切的未知命令报文时重试原请求，重试沿用同一个三秒客户端截止时间。

socket 回归比较整个有序序列，包括 JSON 转义和重复 UUID 的独立发生项。读取首帧后编辑事件，当前结果仍匹配原投影，下一请求读取更新后的标题。定向测试还覆盖空结果、非法日期窗、非法时区、无效 Vault、单行超限、首帧之后断开、服务错误和意外响应种类。`cargo xtask agent validate`、`cargo xtask check`（742 项测试，含文档测试）和示例 Vault 校验均通过。

## 真实 Daemon 与 PTY

| 窗口（含首尾） | 基线 | 候选 JSON 帧载荷（字节） | 候选行数 |
| --- | --- | --- | ---: |
| 2022-06-15 Day | 单帧成功 | 23,722 | 112 |
| 2022-06-13 至 2022-06-19 Week | 单帧成功 | 38,583 | 190 |
| 2022-06-01 至 2022-06-30 Month | 154 字节错误帧 | 65,347 + 34,486 | 346 + 162 = 508 |
| 2020-01-15 Day | 单帧成功 | 7,393 | 38 |
| 2020-01-13 至 2020-01-19 Week | 单帧成功 | 19,995 | 101 |
| 2020-01-01 至 2020-01-31 Month | 154 字节错误帧 | 65,454 + 894 | 332 + 4 = 336 |

对每个成功的窗口，把 Unix socket 的整行拼接结果与同一日期窗的 `VaultQueries::calendar` 逐项比较，含顺序和重复项。两个月份的最后一帧分别有 162 和 4 行，测试确认终止后连接关闭。PTY 启动各月并用 `:view day`、`:view week`、`:view month` 往返。基线两个月均报错，Day 和 Week 能显示。候选两个月均显示完整月历网格和活动计数，Day 和 Week 正常。两种新旧混搭均完成 Day CLI 投影比对及 Day/Week PTY 渲染，2022 年 6 月 Month 保留基线错误。[实测日志，含二进制 SHA-256 和有序行摘要](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month/evidence/live.log)

- 2022 年 6 月 PTY。 [基线](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month/evidence/baseline-2022-06-15-startup-month.screen) · [候选](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month/evidence/candidate-2022-06-15-startup-month.screen)
- 2020 年 1 月 PTY。 [基线](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month/evidence/baseline-2020-01-15-startup-month.screen) · [候选](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month/evidence/candidate-2020-01-15-startup-month.screen)
- 2022 年 6 月交叉版本 PTY。 [旧 Daemon 与新 TUI](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month/evidence/baseline-mixed-2022-06-15-startup-month.screen) · [新 Daemon 与旧 TUI](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/calendar-month/evidence/candidate-mixed-2022-06-15-startup-month.screen)

本次运行的全套本地日志在 `target/item25-evidence/`，包括所有 Day/Week/Month 屏幕、Daemon stdout/stderr（此次两份均为空）、构建和测试输出。`delivery.txt` 记录完整候选 Git SHA 和干净工作树检查。验收测量帧和内容完整性。事项 15 的 Month 重绘耗时需要用联合候选重新采样。

## 复跑

在对应历史候选工作树根目录运行。原测使用 Rust 1.100.0。下列复跑命令统一跟随当前 stable，请同时记录实际编译器版本。`generator` 指向事项 15 附件原件，下列默认值适用于两个相邻 Orca 工作树。

```bash
set -euo pipefail
rustc +stable -Vv
umask 077
scratch=$(mktemp -d /var/tmp/mcbtodo-item25.XXXXXXXX)
mkdir "$scratch/fixture" "$scratch/base"
generator=$(realpath ../tui-latency-baseline/benchmarks/tui-latency/generate.py)
printf '%s  %s\n' 7036cd3f90f5bb67a7f5554643e0801902bfe7ae32abb353d6cb52cf190a917c "$generator" |
  sha256sum --check -
uv run --no-project "$generator" "$scratch/fixture/vault" "$scratch/fixture/expected"
git archive a429008d03c11e425aaf3b9b6039a5a93baa5244 | tar -xf - -C "$scratch/base"
(cd "$scratch/base" && CARGO_TARGET_DIR="$scratch/base-target" \
  cargo +stable build --locked --release -p mcbtodo -p mcbtodo-daemon)
CARGO_TARGET_DIR="$scratch/candidate-target" \
  cargo +stable build --locked --release -p mcbtodo -p mcbtodo-daemon
CARGO_TARGET_DIR="$scratch/candidate-target" \
  cargo +stable build --locked --release -p mcbtodo-daemon --example calendar_projection
uv run --no-project benchmarks/calendar-month/accept.py \
  "$scratch/fixture" "$scratch/base-target/release" "$scratch/candidate-target/release" \
  "$scratch/candidate-target/release/examples/calendar_projection" "$scratch/screens" \
  2>&1 | tee "$scratch/live.log"
cargo test --workspace --locked calendar
cargo xtask agent validate
cargo xtask check
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
```

需提供 `uv`、`tmux`、Rust 和 GNU `sha256sum`。脚本用专用 tmux socket，退出时结束该 tmux 服务和测试 Daemon。需要单独复现红测时，在基线归档中插入候选 `calendar_returns_all_rows_in_projection_order` 的 fixture 构建和 `FrameSize` 断言，再用原 `Request::Calendar` 断言服务返回 `Response::Calendar { items: expected }`。执行 `cargo test --locked -p mcbtodo-daemon calendar_returns_all_rows_in_projection_order -- --nocapture`，基线应以超限错误帧失败。完整 fixture 脚本也会对基线真实重现两个月的错误。

## Phase 3 TUI 联合候选

截至这次验收，`phase3-command-design` 仍在同一个基线，工作树干净。下列是接入时的冲突处理顺序。

1. 在联合工作树合入本提交。TUI 生产代码由 Phase 3 的改动决定。若 `calendar_tests.rs` 的共享 fake socket 有重叠，保留 Phase 3 的操作和视图断言，让客户端请求断言使用 `CalendarStream`，假响应使用 `wire::write_calendar`。专门测旧 wire 的 fake 继续发送原 `Calendar` 帧。
2. 若 Phase 3 同时扩展协议，保留两个 Calendar 请求和两个响应形状，合并 `Server::reply`、连接层和其他穷尽匹配。新版客户端的结果仍归一为 `Response::Calendar`，保留原有的缓存失效和选择语义。合并文档中的新命令与分帧说明。
3. 在联合 SHA 上复跑 socket 回归和此处的真实验收。若 Phase 3 改变了切视图命令，按联合命令入口调整 PTY 驱动，仍验证启动 Month 和 Day → Week → Month。重新验证两个月份的有序投影，再用事项 15 的负载与采样边界测联合候选延迟。
