# Phase 3 TUI Workspace 联合验收（2026-11-30）

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-joint-acceptance)。当前复测见[工程手册](../../docs/engineering.md)。

源码候选为 `0dcac9eff4488a47141e91a16e48033d782588a1`，Git tree 为 `19e0eb31d1d5ab03fece083e9454dcea31c6c5a3`。下表保留当时的本地提交号。主线中[对应的候选源码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/d1d17610f093aec1a40dd5410724821d0d54cf2e)与 `0dcac9e` 的差异仅涉及历史记录。二进制摘要、测量命令、退出码和时间汇总见本页末尾。

| 固定内容 | 候选中的提交 |
| --- | --- |
| Command Registry、Modal Keymap、Command Palette | `90d14f6`、`fdc5bed` 及后续修正 |
| Tasks／Projects、Quick Capture、Undo、日历分栏首页 | `d35cc7c`、`e24bdd7`、`a8b8dac` |
| 原生任务完成历史、后台 Calendar | `3dca1e0`、`6b25fcc` |
| #69 Vault 写锁释放及历史写入适配 | `bfe714b`、`cdb020a`，源修复 `0ad6938826ae008d30f622041687a75fb56b31e3` |
| 联合测量的修复 | `319a8e4`、`c3d6f42`、`0dcac9e` |

## 真实 PTY 验收

| 指标 | 验证结果 |
| --- | --- |
| 普通任务可独立捕获 | Tasks 中按 `n`、输入标题、`Enter`。落盘记录无项目和父任务，列表选中新 UUID。取消另一份草稿后文件数一致。 |
| 日常修改无需编辑器 | 通过 `p` 表单设截止日，通过 `:work-item plan` 填起止时间。同一 Vault、同一 UUID 连续捕获、安排、完成并读历史。假 `EDITOR` 和 `VISUAL` 探针始终未启动。 |
| Normal Mode 单键完成 | 一次 `c` 完成。重复 `c` 保留原文档字节及唯一 Completed 记录。`u Enter` 撤销后同一任务回到活动状态，F4 的 WorkItem History 显示 Completed 和 Reopened，时间含 `+08:00`。`u Esc` 取消以及外部写入造成的 stale 保存均核对了源码字节。 |
| 常用视图不超过三键 | `Space u s` 到 Tasks、`Space u p` 到 Projects。`1`／`2`／`3` 各一键切换 List／Tree／Board。日／周／月使用 `d`／`w`／`m`，在起始日期不变时逐项核对。 |
| Space 提示与键位同源 | 改写视图入口后，Space 菜单、选择模式 Help 与 Normal Help 显示 `Space o`，输入同一新序列进入目标视图。回放同时检查冲突配置回退、取消前缀、旧选择键和 F5 Palette 的动作选择。 |
| 面板焦点与窄屏 | List／Tree／Board 选不同 UUID，Inspector 返回各自来源及 UUID。Projects Tree 在 46 个子任务的滚动范围内，从 110×52 缩到 28×6 再拉宽，保留末端选中行。日历也核对了跨月 occurrence、Detail、28×6 和返回栈。 |
| Unicode、较高对比及旧操作 | 双路 Calendar 核对中文标题、Unicode 边框和选中标记，共 12 个场景、60 帧。Pane 双路各运行默认色、高对比色和高对比 `NO_COLOR`，Modal 额外验证 Proposal 确认／取消、Help 和旧兼容路径。较高对比验证覆盖终端输出与布局。 |
| 后台查询 | 暂停隔离 Daemon 时仍可打开 Palette、换面板和发出替代查询，恢复后只显示最新 Saved View。独立 IPC 中继暂扣 3 帧 Month 回复，Agenda 同一天的 `08:00–08:30` occurrence 在 12.952 ms 可见，释放旧 Month 后保持该 Agenda。另一次在 Month 回复仍暂扣时，`q` 到正常退出用时 3.166 ms。 |

动作键数不计标题、日期或 UUID 的文本输入。篇幅之外的键序、等待条件和采集方式由 Pane、Modal 与 Calendar 回放实现。

## 大 Vault 测量与复测

复用事项 15 的确定性 release 数据，共 **10,240 个原生 WorkItem + 4 个 v1 对照**，额外含 5 个 Projects。数据树 SHA-256 为 `8e7d8daa9e7fc7a8c9518815ffa25e7cbcf94472e5475275e75c22e63105046d`。基线 `6b25fcc1451d946e05a0e37a4c7c194178b89446` 与候选使用同一输入。[主线中的基线源码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/223e88604265f8c2efd483ceac3c516867323cdc)可用于回查。全文件清单仅存于未发布的原始归档。构建数据见固定生成器。[数据集和复跑](../../benchmarks/native-workitems/README.md)

本机 Linux `7.3.6-16-omarchy` AArch64，20 逻辑 CPU（10 Cortex-X925、10 Cortex-A725），约 120 GiB RAM，`/var/tmp` 为 Btrfs，Rust 1.100.0。测量在 110×52 的真实 PTY 中运行，使用 `xterm-256color`、`NO_COLOR=1`、`C.UTF-8` 和 `Asia/Shanghai`。从向 PTY master 写入前取样，到解析器读到匹配的屏幕帧为止，包含字符处理和 PTY 传输。P95 使用最近秩，每组剔除 3 次预热。稳态组先等首页数据到齐，首次进入 Tasks 另开会话。中继确实收到了被暂扣的请求，在采样完成后释放。

| 输入到可见变化 | 样本 | 基线 P95（ms） | 候选 P95（ms） |
| --- | ---: | ---: | ---: |
| Daemon 同月日期反馈 | 50 | 6.865 | 5.049 |
| Daemon 跨月日期反馈 | 50 | 6.707 | 3.825 |
| Daemon 跨月数据到齐 | 50 | 192.487 | 19.857 |
| 本地同月日期反馈 | 50 | 4.109 | 4.134 |
| 本地跨月日期反馈／数据到齐 | 50 各 | 5.317／6.301 | 5.790／6.785 |
| Daemon Tasks Board／List | 25 各 | 5.036／3.815 | 4.899／4.271 |
| 本地 Tasks Board／List | 25 各 | 3.630／3.627 | 3.609／4.118 |
| Daemon／本地首次进入 Tasks，有界数据行可见 | 25 各 | 未做重复抽样 | 21.132／15.416 |
| 暂扣 Month 时开／关 Space 菜单 | 25 各 | 3.000／2.875 | 2.168／2.162 |
| 暂扣 WorkItem 查询时切 Board／List | 25 各 | 未采样 | 2.722／3.629 |

候选上表各组 P95 均低于 **50 ms**。单次基线 Tasks 有界数据行需 59.984 ms（Daemon）和 76.445 ms（本地），候选同一序列为 22.602 和 12.806 ms。单次值用于定位加载次序，重复开会话的候选结果另列于表中。

- Calendar 和 Outline 各次 IPC 反复扫描同一组 Markdown。`319a8e4` 将两个读路径接入 WorkspaceService 的已校验 `QueryCache`，保留 Vault 身份、外部修改及写后失效，并按请求时区投影。738 行、3 帧的二月 Calendar IPC P95 由 178.116 降至 9.282 ms（n=25）。待查询时的 TUI 轮询由 50 ms 调整为 4 ms，空闲时仍为 50 ms。
- Tasks 首屏的有界查询在单条读取执行通道上被完整 Outline 排队阻塞。`c3d6f42` 先提交 List／Board 的有界查询，`0dcac9e` 保留已选 Tree 焦点并等待完整树再初选。10,249 行、87 帧的完整 Outline IPC P95 由 220.082 降至 **54.410 ms**（n=25），仍高于 50 ms。该值是全部行接收耗时，表中的 Tasks 首屏数据与输入反馈已单独实测。

## 常规渲染

独立诊断 release 从同一 Git tree 应用计时补丁。采样从 `present(&state, &vault)` 前到 `terminal.draw` 返回，包含 ScreenModel 投影、绘制、终端差分和已发生的终端写入。样本在 Quit 后写入 stderr。下表统计无弹层帧，包含启动和视图切换，完整样本保留弹层和加载帧。此区间在 TUI 进程内计时，显示器刷新与字体栅格化未测量。[计时补丁](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-joint-acceptance/render-profile.patch)

| 渲染路径 | 帧数 | 最小／中位数／P95／最大（ms） |
| --- | ---: | --- |
| Daemon Month | 171 | 0.259／1.567／5.142／6.209 |
| Daemon Tasks | 58 | 0.454／1.092／2.074／2.225 |
| 本地 Month | 113 | 0.759／2.051／4.120／5.192 |
| 本地 Tasks | 58 | 0.761／1.308／1.533／3.628 |
| 暂扣 Calendar 查询，Month | 33 | 0.372／0.526／1.333／1.617 |
| 暂扣 WorkItem 查询，Tasks | 58 | 0.488／0.748／0.784／1.509 |

各组最大值均低于 **16.7 ms** 的常规渲染目标。

## 门禁与归档

Linux AArch64 上，Vault 与 workspace 默认并行测试、`MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check`、Agent 校验、示例 Vault 校验、Calendar／Modal／Pane PTY、Calendar 乱序和退出探针以及 `smoke-work-query`、sandbox、systemd user service smoke 全部成功。Sandbox 使用 bubblewrap 0.13.1 和 Nushell 0.117.0，systemd 为 262。首次 sandbox 运行的 `--bin-dir` 位于 `/var/tmp`，stdio 插件的规范路径被祖先目录权限检查拒绝。随后将同摘要的二进制复制到家目录下的私有目录，保留 `TMPDIR=/tmp` 以满足 Unix socket 路径上限，完整 smoke 通过。两个中间失败和最后通过均已保留日志。其他平台和剩余 §18 旅程由后续阶段验收。

以下命令对应[包含回放脚本的历史快照](https://github.com/MCB-SMART-BOY/mcbtodo/tree/ea8f2ebb8d264e2195ec5d52798b13a5b68751e3)，从该快照的仓库根目录运行。`bins` 指向同一候选构建的固定二进制目录，`out` 指向一个尚不存在的测量目录。Sandbox 使用家目录下的私有 `bin`，将同样的三个二进制复制进去。

```sh
cargo build --release --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
cargo test --locked -p mcbtodo-vault
cargo test --workspace --locked
MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check
cargo xtask agent validate
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
bash evidence/phase3-modal-keymap/replay.sh "$bins/mcbtodo" "$bins/mcbtodo-daemon"
bash evidence/phase3-pane-workspace/replay.sh "$bins/mcbtodo" "$bins/mcbtodo-daemon"
uv run --no-project evidence/phase3-calendar-panes/verify_calendar_panes_pty.py "$PWD" "$bins" "$calendar_out"
cargo xtask smoke-work-query --bin-dir "$bins"
TMPDIR=/tmp cargo xtask smoke --sandbox --bin-dir "$trusted_bins"
cargo xtask smoke-systemd --bin-dir "$bins"
uv run --no-project benchmarks/native-workitems/generate.py "$fixture_out"
uv run --no-project evidence/phase3-joint-acceptance/perf.py "$bins" "$fixture_out/vault" "$out" --repeat-task-entry
for scenario in agenda quit; do
    PYTHONDONTWRITEBYTECODE=1 bash evidence/phase3-joint-acceptance/calendar-order/replay.sh "$bins" "$fixture_out/vault" "$scenario"
done
```

[历史测量摘要与退出码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-joint-acceptance/results)包含 10 份文件。含原始样本、日志和屏幕帧的 `raw-evidence.tar.zst` 未随仓库发布。持有原始归档时，可用[归档校验表](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase3-joint-acceptance/raw-evidence.sha256)核对摘要。
