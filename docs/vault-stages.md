# 如何测量 Vault 更新

<a name="vault-写入外部编辑与依赖图更新"></a>

要定位“改一项工作，整个工作台都慢”，分别量出排队、写前核对、发布、投影和客户端接收。先用固定样本验证结果相同，再比较时间。这里给出当前代码的复测入口，旧版测量与演进建议见[原始单图实验](archive/vault-stages.md)。

## 选一个对照

| 要区分的开销 | 程序 | 固定哪些输入 |
| --- | --- | --- |
| 完整交换快照与实时图 | [vault_stages](../apps/mcbtodo/examples/vault_stages.rs) | 同一工作树、夹具、操作顺序，分别用 `snapshot` 和 `live`，逐项核对原生图和传输结果 |
| 各读一遍、共用观察、增量传输、按路径捕获 | [vault_views](../apps/mcbtodo/examples/vault_views.rs) | `independent`、`shared`、`verified_delta`、`delta` 四种模式，依次检查图、大纲、日历、提醒与搜索 |
| 漏事件、受管理写入、重启 | [变化捕获](../crates/vault/src/session/experiments.rs)、[恢复](../crates/vault/src/session/recovery.rs) | 目录形状、文件数、每次触及的路径数、文件系统和缓存状态 |
| 多线程提交与扇入扇出 | [runtime_workload](../crates/application/tests/runtime_workload.rs) | 每项的前置数、后继数、变化范围、相同分区和独立分区 |
| 服务排队到真实客户端 | [daemon_views](../apps/mcbtodo-daemon/examples/daemon_views.rs) | 并发读者数、版本、窗口、外部修改与写入次序 |
| 真实管道、批量完成 | [命令管道](complete-pipelines.md)和[批量完成](done-batch.md) | 进程启动、管道内容、批内顺序、同步次数与最终事件集合 |

## 从一次小规模核对开始

在 Linux 仓库根目录执行。程序在临时目录运行，`TMPDIR` 决定实际存储设备。用短的绝对路径，便于本地 socket 建立连接。项目使用[已发布的 Meros](meros-integration.md)，无需相邻源码仓库。

```sh
cargo test --locked -p mcbtodo-vault --test session --test watch
cargo test --locked -p mcbtodo-application --test vault_stages --test concurrent_views
cargo build --locked --release -p mcbtodo --example vault_stages --example vault_views
cargo build --locked --release -p mcbtodo-daemon --bin mcbtodo-daemon --example daemon_views
bin="${CARGO_TARGET_DIR:-target}/release"
out=$(mktemp -d)
"$bin/examples/vault_stages" 1 snapshot > "$out/snapshot.jsonl"
"$bin/examples/vault_stages" 1 live > "$out/live.jsonl"
"$bin/examples/vault_views" 1 all synthetic-128 > "$out/views.jsonl"
"$bin/examples/daemon_views" "$bin/mcbtodo-daemon" 2 128 1 > "$out/daemon.jsonl"
```

2026-12-18 在 Linux AArch64、Rust 1.100.1、tmpfs 上以 0.2.3 实跑上述命令。两种单图模式各返回 78 条，逐条核对夹具、操作、响应 SHA-256、节点数、边数和帧数，全部一致。多视图与 Daemon 示例分别输出 140、15 条。

首轮用于检查输出。正式比较要在同一设备上交错运行多轮，分别保留冷启动与稳态结果。不能把 tmpfs 的同步时间当作 Btrfs 结果。下列实验默认由普通测试跳过。

```sh
MCBTODO_CAPTURE_SIZES=128,1024 MCBTODO_CAPTURE_SAMPLES=4 MCBTODO_CAPTURE_ROUNDS=2 \
  cargo test --locked --release -p mcbtodo-vault --lib -- session::experiments::capture_cost --ignored --nocapture
cargo test --locked --release -p mcbtodo-vault --lib -- session::recovery::restart_cost --ignored --nocapture
cargo test --locked --release -p mcbtodo-application --test runtime_workload -- --ignored --nocapture
```

## 读懂结果

[CaptureTimings](../crates/vault/src/coverage.rs)和 [GraphTimings](../crates/application/src/meros_graph.rs)的 `_ns` 字段以纳秒计。捕获总时长包含内部阶段。锁内固定观察的成本可能同时计入 `write_ns` 与 `capture_ns`。各阶段中位数也不能直接相加。

| 先看什么 | 何时需要继续拆分 |
| --- | --- |
| `owner_wait_ns` 与 `write_ns` | 排队占比大时先看慢作业和同分区串行，检查是否有重复请求能合法共享 |
| `scans`、`metadata_checks`、`directory_checks`、`path_reads` | 即使只重读一个文件，开放模式仍可能核对全部已知文件元数据。对照[预检边界](vault-capture.md) |
| `parsed`、`reused_edits`、`validation_ns`、`graph_builds` | 只改正文却大量重新解析，先查缓存和修订匹配。新增节点、改依赖则可能合法触发全图验证 |
| `mapping_ns`、`update_ns`、`blocked_rechecks`、`topology_rebuilt` | 先分开看映射、Store 提交和后继重算，再决定是否调整[物化关系](meros-integration.md) |
| `daily_ns`、`outline_ns`、`calendar_ns`、`reminders_ns`、`response_ns` | 比较窗口大小、重置和补丁。协议编码、进程启动和用户看到的画面另测 |

复测报告至少写清版本、文件系统、样本规模、预热与有效次数、操作对应的文档及边数、是否触发回退。涉及发布时还要比较事件顺序、目录同步和重启后的状态。[历史实验目录](archive/README.md)按阶段列出了原始样本与当时的局限。

<a name="覆盖与切换结果"></a><a name="比较方法"></a><a name="大图完成一次的成本"></a><a name="变更范围与代价"></a>
<a name="只更新状态的收益"></a><a name="如何进一步接近变化量"></a>

[按原章节标题查阅历史全文](archive/vault-stages.md) · [工程历史目录](archive/README.md)
