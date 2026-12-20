# 大 Vault TUI 性能基线

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency)。当前复测见[工程手册](../../docs/engineering.md)。

基线为 `a429008d03c11e425aaf3b9b6039a5a93baa5244`，采样日期为 2026 年 11 月 25 日（Asia/Shanghai）。对照采用任务书 §18 给出的输入 P95 50 ms 和常规重绘 16.7 ms 目标。本次把各重绘组的总耗时 P95 与 16.7 ms 比较，同时列出最大值。

## Fixture 和机器

事项 11 的确定性合成生成器产生 33,465 份 Markdown，包括 10,000 个 Task、22,500 个 WorkUnit、125 个 Project 和 840 个 CalendarEvent。独立 daemon 的 Outline 输出与生成器预期逐字节一致，实际查询得到 32,625 行，含全部 10,000 个 Task。采样后重新核对每份 Markdown 的 SHA-256。排序后的清单摘要为 `7321577d687245ac2ad47c18eea26c09b4050a252964e4629f9ac56189a98687`。 [Fixture 分布](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/fixture.json) · [查询核对](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/outline-verified.txt) · [清单摘要](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/fixture.sha256) · [采样后核对](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/vault-verified.txt)

本机 Linux `7.3.0-79-omarchy`，aarch64，10 核 Cortex-X925（最高 4.004 GHz）与 10 核 Cortex-A725（最高 2.808 GHz），约 120 GiB RAM，Btrfs `ssd` 挂载，Rust 1.100.0，Cargo `--locked --release`。系统保留桌面负载，进程可在 CPU 0–19 调度。两项基准串行执行，无人为施加的负载，采样前完成构建。进程使用新的临时 HOME、配置和自有 daemon。生成、验证和首次 Outline 查询先于采样，保留 OS 文件页缓存。记录机器与工具链的 `baseline/run/environment.txt` 未随仓库发布。[发布二进制摘要](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/binaries.sha256)

## 输入计时边界

- 通过 Linux PTY 启动发布版 `mcbtodo tui --date 2022-06-15`，`TERM=xterm-256color`、`LANG=C.UTF-8`，恢复到 Outline。使用 100×30 和 28×6。每种尺寸和状态运行两个独立 TUI 会话。等待首次选中 Project 后再静置并处理输出 150 ms。就绪组的四个按键按固定顺序交替，按键前处理输出 13–29 ms，每轮改变间隔。每会话每键保留 3 次预热和 20 次正式尝试。
- 时钟从本地进程调用向 PTY master 写入单字节按键之前开始，到 `vt100` 解析收到的 ANSI 后，首次看见目标屏幕状态为止。检查 alternate screen 和 Outline 标题。`j`（`6a`）把 `›` 从 `Phase 0 Project 001` 移到 `Phase 0 Task 00080`，`k`（`6b`）反向移动。Space（`20`）要求标题显示 `MENU` 且菜单显示 `c create` 和 `Esc back`。Esc（`1b`）要求菜单消失并恢复 Project 焦点。采样同时核对源状态，要求目标状态在按键前尚未出现。该口径包含 PTY 传输、调度、输入处理、应用绘制及观测端解析，终点是字符单元格状态。桌面终端合成和物理按键与显示器均在此边界之外。
- 查询组按 `r` 请求刷新，等待屏幕显示 `Loading Outline…`，同时确认 Unix socket 中继已向真实 daemon 发送 Outline 请求。中继在观察到 Space 打开菜单后继续暂缓响应，供附加刷新实验使用。Space 的计时仍从写入该按键开始，刷新触发和等待 `Loading Outline…` 都先于这段计时。正式统计要求按键前后两次零等待轮询均显示上游 socket 不可读。它证明两个采样点尚无可读回包，且客户端未收到回包，daemon 内部执行阶段无法从该探针分辨。该组刻画响应到达前的输入，可另以自然回包组量化回包安装和输入竞争。
- 每个按键限时 1 s。原始记录保留计划序号、按键、终端尺寸、前后屏幕、耗时、超时或错误、上游探针、PTY 字节数和 1 分钟负载。纳入条件为正式尝试、符合屏幕条件、`status=ok`，查询组再满足两次探针条件。P95 使用 nearest rank（第 `ceil(0.95 × n)` 个有序样本），中位数取中间值的均值。启动以独立样本记录。

## 常规重绘计时边界

`release_cached_redraw` 运行生产 `session::present` 和 `render::draw`。Day 使用 2022-06-15，Outline 使用全量 32,625 行，两者都先用真实 daemon 填充 TUI 查询缓存。在同一已缓存视图来回切换焦点索引 0/1，每组 10 次预热和 100 次正式绘制。总耗时从 `present` 之前到模型释放之后，分段记录投影、`Terminal::draw`、模型释放。投影包含从客户端缓存取数及生成 ScreenModel。绘制包含 Ratatui 差分、Crossterm ANSI 编码和写入器 flush，输出端为 `/dev/null`。PTY 写入、终端消费者、输入处理、查询 IPC 与进程启动均在此计时边界之外。每行另存 ANSI 字节数及 flush 次数，成功样本须有终端输出。

两个 Month 试跑分别使用 2022 年 6 月和 2020 年 1 月。daemon 的 Calendar 单帧超过 64 KiB，未能填充 Month 缓存，因而正式日历组采用 Day。Month 这两次是查询失败，未产生重绘耗时。 [2022-06 日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/pilots/month-2022-06.log) · [2020-01 日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/pilots/month-2020-01.log)

## 正式结果

采样窗口为 14:32:29–14:34:05（UTC+08:00）。正式样本的 1 分钟负载为 2.47–3.35。采样前后记录了 CPU、I/O 和内存 PSI。 [起始负载](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/sampling-start.txt) · [结束负载](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/sampling-end.txt)

| Outline 输入状态 | 按键 | 列×行 | 纳入/尝试 | 中位数 ms | P95 ms | 最大值 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 就绪 | `j` | 100×30 | 40/40 | 7.544 | 10.177 | 11.164 |
| 就绪 | `k` | 100×30 | 40/40 | 7.766 | 10.045 | 10.812 |
| 就绪 | Space | 100×30 | 40/40 | 1.548 | 2.901 | 3.118 |
| 就绪 | Esc | 100×30 | 40/40 | 7.578 | 10.619 | 10.750 |
| 查询中 | Space | 100×30 | 40/40 | 0.959 | 1.605 | 2.121 |
| 就绪 | `j` | 28×6 | 40/40 | 7.240 | 10.186 | 11.326 |
| 就绪 | `k` | 28×6 | 40/40 | 7.349 | 9.919 | 10.759 |
| 就绪 | Space | 28×6 | 40/40 | 1.113 | 1.983 | 2.348 |
| 就绪 | Esc | 28×6 | 40/40 | 7.056 | 9.795 | 10.716 |
| 查询中 | Space | 28×6 | 40/40 | 0.715 | 1.547 | 2.098 |

所有输入组达到 50 ms P95 目标。400 次正式尝试与 60 次预热均命中目标屏幕，超时、I/O 错误、屏幕前置条件失败和上游已可读排除均为 0。PTY 原始样本 `baseline/run/pty.jsonl` 未随仓库发布，保留了[汇总](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/summary.json)。

| 重绘视图 | 输入记录 | 列×行 | 纳入/尝试 | 总中位数 ms | 总 P95 ms | 总最大值 ms | 投影 P95 ms | 绘制 P95 ms | 模型释放 P95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Day | 112 | 100×30 | 100/100 | 0.196 | 0.202 | 0.204 | 0.036 | 0.165 | 0.003 |
| Day | 112 | 28×6 | 100/100 | 0.128 | 0.134 | 0.136 | 0.035 | 0.097 | 0.002 |
| Outline | 32,625 | 100×30 | 100/100 | 4.615 | 4.759 | 5.483 | 1.126 | 2.990 | 0.674 |
| Outline | 32,625 | 28×6 | 100/100 | 4.525 | 4.622 | 5.248 | 1.082 | 2.898 | 0.662 |

四个重绘组的总 P95 和最大值均低于 16.7 ms。400 次正式样本及 40 次预热均产生了 ANSI 输出和 flush，绘制错误为 0。各分段 P95 独立计算。 [重绘原始样本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/render.jsonl)

## 独立观察

| 指标 | 100×30 | 28×6 |
| --- | ---: | ---: |
| 新 TUI 进程启动到首次可见 Project 焦点，2/2 成功，范围 ms | 1,426.3–1,479.4 | 1,470.3–1,581.7 |
| 解除中继等待到重新看见 Project 焦点，40/40 正式成功，P95 ms | 812.9 | 767.6 |
| 就绪 TUI 会话 `VmHWM`，两个进程的范围，KiB | 39,740–39,820 | 40,804–40,860 |

新进程的客户端缓存为空，daemon 已启动且文件页缓存经过验证和查询预热。刷新样本沿用查询组的 `r`，关闭菜单并观察到 `Loading Outline…` 后从释放中继开始计时，包含 daemon 剩余查询、响应传输、客户端安装结果和绘制。各尺寸另有 6 次刷新预热，均成功。独立 daemon 的 `VmHWM` 从 118,640 KiB 增至 120,688 KiB，包含验证查询及正式采样期间运行，不能分摊到单次刷新。 [启动、刷新和 TUI RSS 原始样本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/extra.jsonl) · [daemon 采样前内存](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/daemon-memory-before.txt) · [daemon 采样后内存](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/run/daemon-memory-after.txt)

## 可归因结论与复测

- 就绪 `j`、`k` 和 Esc 的 P95 为 9.80–10.62 ms，打开菜单的 P95 为 1.55–2.90 ms。Outline 的屏幕模型投影遍历所有行，绘制为全部行构造 `ListItem`，导航还会构造行焦点向量。两个终端尺寸下 Outline 绘制 P95 接近，计时结果和源码都支持优先检查全量行处理。现有分段可定位到投影和绘制，无法量化每个分配或导航调用。 [焦点向量](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/tui/src/tui/mod.rs#L392) · [投影](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/tui/src/tui/screen_model.rs#L789) · [绘制](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/tui/src/tui/render.rs#L521)
- 空客户端缓存启动和重新查询的耗时均高于就绪输入。daemon 的 `query_outline` 调用 `VaultQueries::outline`，后者加载 Vault snapshot 后生成 Outline。刷新计时覆盖整条剩余链路，解析、投影、序列化、调度和 IPC 的份额需要 daemon 与客户端分段采样才能判定。 [daemon 查询入口](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/apps/mcbtodo-daemon/src/server.rs#L462) · [应用查询](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a429008d03c11e425aaf3b9b6039a5a93baa5244/crates/application/src/lib.rs#L1102)
- 后续候选使用同一生成器摘要、同机同负载协议、相同尺寸和按键判定分别复跑。比较各组 P95、成功数、探针排除数和刷新/启动单列结果。若要测量自然回包安装与输入竞争，单列直连自然回包组并保留相同屏幕判定。若候选修复 Calendar 帧限制，Month 可用同一生成器新增独立对照组。

以下命令对应[携带原始基准驱动的历史快照](https://github.com/MCB-SMART-BOY/mcbtodo/tree/91a2f8edabf2a711c8debe33132122d00b20ec81)。脚本会在新输出目录生成样本和汇总。第二个参数可选 `both`、`pty` 或 `render`。脚本要求 Linux、Rust 1.100.0、`uv`、`jq`、`rg` 和标准系统工具，输出目录须是尚未创建的路径。`CARGO_TARGET_DIR` 可指向自有的已有构建缓存。证据包含具体的 release 构建及测试命令。

```sh
bash benchmarks/tui-latency/run.sh /var/tmp/mcbtodo-benchmark-retest
bash benchmarks/tui-latency/run.sh /var/tmp/mcbtodo-render-retest render
jq -s -f benchmarks/tui-latency/summary.jq \
  /var/tmp/mcbtodo-benchmark-retest/pty.jsonl \
  /var/tmp/mcbtodo-benchmark-retest/render.jsonl
```

[复跑脚本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/91a2f8edabf2a711c8debe33132122d00b20ec81/benchmarks/tui-latency/run.sh) · [实际命令记录](https://github.com/MCB-SMART-BOY/mcbtodo/blob/91a2f8edabf2a711c8debe33132122d00b20ec81/benchmarks/tui-latency/baseline/run/commands.log) · [生成器](https://github.com/MCB-SMART-BOY/mcbtodo/blob/91a2f8edabf2a711c8debe33132122d00b20ec81/benchmarks/tui-latency/generate.py) · [PTY 基准](https://github.com/MCB-SMART-BOY/mcbtodo/blob/91a2f8edabf2a711c8debe33132122d00b20ec81/xtask/src/smoke/latency.rs) · [重绘基准](https://github.com/MCB-SMART-BOY/mcbtodo/blob/91a2f8edabf2a711c8debe33132122d00b20ec81/crates/tui/src/tui/latency_bench.rs)

独立 `render` 模式已复跑。100×30 的 Day 和 Outline 总 P95 分别为 0.201 ms 和 5.123 ms，28×6 分别为 0.131 ms 和 5.049 ms。四组共 400 次正式重绘全部成功。 [独立重绘汇总](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/render-only/summary.json) · [独立重绘原始样本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/render-only/render.jsonl)

仓库 `cargo +1.100.0 xtask check` 通过，覆盖格式、Clippy 和工作区测试。示例 Vault 的临时副本通过 `validate`。 [仓库检查](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/xtask-check.log) · [示例验证](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/tui-latency/baseline/example-validate.log)
