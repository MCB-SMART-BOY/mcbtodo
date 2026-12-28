# 如何测量 Vault 更新

<a name="vault-写入外部编辑与依赖图更新"></a>

要定位“改一项工作，整个工作台都慢”，分别量出排队、写前核对、发布、投影和客户端接收。先用固定样本验证结果相同，再比较时间。这里给出当前代码的复测入口，旧版测量与演进建议见[原始单图实验](archive/vault-stages.md)。

[连续写入实验](vault-authority.md)单独测独立原型的提交、追读、检查点、压缩与重开。下表跟踪现有 Markdown 路径。两者的提交边界、执行输入及可见性不同，不能直接相除得出提速倍数。

## 选一个对照

| 要区分的开销 | 程序 | 固定哪些输入 |
| --- | --- | --- |
| 完整交换快照与实时图 | [vault_stages](../apps/mcbtodo/examples/vault_stages.rs) | 同一工作树、夹具、操作顺序，分别用 `snapshot` 和 `live`，逐项核对原生图和传输结果 |
| 各读一遍、共用观察、增量传输、按路径捕获 | [vault_views](../apps/mcbtodo/examples/vault_views.rs) | `independent`、`shared`、`verified_delta`、`delta` 四种模式，依次检查图、大纲、日历、提醒与搜索 |
| 漏事件、受管理写入、重启 | [变化捕获](../crates/vault/src/session/experiments.rs)、[恢复](../crates/vault/src/session/recovery.rs) | 目录形状、文件数、每次触及的路径数、文件系统和缓存状态 |
| 多线程提交与扇入扇出 | [运行时基准](../crates/application/benches/runtime/workloads.rs) | 每项的前置数、后继数、变化范围、相同分区和独立分区 |
| 服务排队到真实客户端 | [daemon_views](../apps/mcbtodo-daemon/examples/daemon_views.rs) | 并发读者数、版本、窗口、外部修改与写入次序 |
| 文件、事件与恢复 | [业务提交对照](vault-commit.md) | 业务全程、存储模型和中断重开分开测量 |
| 真实管道、批量完成 | [命令管道](complete-pipelines.md)和[批量完成](done-batch.md) | 进程启动、管道内容、批内顺序、同步次数与最终事件集合 |

## 工作依赖的变化传播

在本地 Btrfs 的短路径目录设置 `TMPDIR` 后运行 `cargo xtask bench dependencies`。[测量程序](../crates/application/benches/runtime/dependencies.rs)使用真实 Vault、Meros Runtime 和订阅查询，回放到独立客户端。输入为 128、1,024 项构造库，开放模式覆盖稀疏、链、菱形、扇入、扇出、邻近移动和首尾移动。受管理模式另跑 1,024 项的链、扇入与两种移动。故障用例覆盖写后覆盖、成环、修复和两次提交净抵消。截止日对照和精确改边命令共用同一份工作文档。`cargo xtask bench live-graph` 只计适配器。

以下为 2026-12-19 的 1,024 项对照。Linux AArch64、Rust 1.100.1、CPU 16–19，三个独立进程对，每格预热一次后记录 9 次，取进程中位数的中位数。对照为迁移前的工作树加计时点。正式采集将截止日和日常命令作为独立驱动运行，现已并入上述命令。各阶段可以重叠，文件编辑等待、进程启动和 IPC 均不计入。

| 操作 | 原实现 | 迁移后 | 计算量 |
| --- | ---: | ---: | --- |
| 链尾恢复前置，写前规划 | 703.9 µs | 2.2 µs | 原次序可保留，无需访问排序槽 |
| 同一操作，业务写入与首读 | 22.32 ms | 21.92 ms | 新版暂存与同步分别约 9.71、9.88 ms |
| 外部恢复链尾，观察校验 | 801.8 µs | 14.3 µs | 读取并解析一个文件 |
| 同一外部编辑，首读 | 1.218 ms | 0.391 ms | 从编辑器写完之后计时 |
| 相邻和首尾移动，图缓存更新 | 119.1 / 278.3 µs | 7.6 / 23.3 µs | 分别涉及 2 和 1,024 个位置，客户端都只重插一行 |
| 开放编辑，扇入恢复，业务写入与首读 | 33.50 ms | 29.57 ms | 复核 1,024 份文件，保护检查从 8.31 降到 4.08 ms |
| 受管理，扇入恢复，业务写入与首读 | 33.01 ms | 23.53 ms | 满足单写入者和监听条件后，复核 1,024 → 2 份 |
| 开放编辑，日常命令加一个前置 | 32.24 ms | 27.87 ms | 图规划 494.4 → 1.2 µs，仍核对 1,023 个前置 |
| 受管理，同一日常命令 | 32.09 ms | 23.30 ms | 复核前置 1,023 → 1 份，目标单独检查 |
| 稀疏图恢复，业务写入与首读 | 21.02 ms | 22.04 ms | 进程中位数范围重叠 |
| 外部非法环修复后重读 | 17.48 ms | 17.81 ms | 拒绝非法观察后重建基线 |

`trusted_edges` 缺失表示消费者须自行核对，零表示关系净变化已确认为空。`dag_compared` 是比对的原前置数，`dag_visited` 是排序探测次数，`dag_traversed` 是修复读取的邻接数，`dag_moved` 是变化的连续区间长度。`graph_reused` 计采纳的计划或完整图。`writes.batch` 只描述最后一笔发布，两次相反提交的 `write_ns` 包含两次写入。完整工作行仍可能返回大量邻接 UUID。见[职责与回退](meros-integration.md)。

## 今日和日历共享的工作区

在有可靠 inotify 的 Linux 本地文件系统上，从[独立开发终端](engineering.md#从故障选入口)运行，使用短路径的 `TMPDIR`。输出路径放在仓库外。

```sh
out=$(mktemp -d)
cargo xtask bench workspace --units 8192 --samples 12 > "$out/open.jsonl" 2> "$out/open.log"
cargo xtask bench workspace --units 8192 --samples 12 --managed > "$out/managed.jsonl" 2> "$out/managed.log"
cargo xtask bench workspace-stages > "$out/stages.jsonl" 2> "$out/stages.log"
cargo xtask smoke overflow
```

- [跨进程对照](../xtask/src/workspace_bench.rs)在临时 HOME 启动真实 Daemon。`--bin-dir` 可指定已构建的 `mcbtodo` 所在目录，用于复测相同 IPC 版本的程序。跨版本比较时，每组使用匹配该版协议的驱动。检查 `attach` 后的监听描述符数量。按每轮的 `case` 与 `sample` 配对，将两次 socket 请求的 `ns` 相加后再计算分位数。`write` 单列。`syscr` 包含文件、配置、通知和套接字等进程读取调用，不能当作 Markdown 数量。
- [分阶段对照](../crates/application/benches/runtime/workspace.rs)生成 128、1,024、8,192 个工作单元，按开放与受管理写入、有无活动月历交叉运行。第 0 轮预热。月历有与单元数相同的可见条目，目标日只有一项。交替由今日或日历先读。对照标题、修订、订阅补丁和独立重载。`midnight` 指改查次日，系统时钟保持原样。
- `writes.target_guard_reads` 记录单文档替换的最终正文比对。`writes.echoes` 统计已经辨认的回显。`capture.reused_edits` 指投影复用了发布时产生的解析结果。`parsed` 和 `validations` 分别统计捕获时解码的文档及校验批次，不含命令构造、候选文档解析和业务检查。`view.vault` 与外层 `capture` 是同一观察，避免重复相加。
- `calendar_work` 和 `view.calendar_work` 分别记录发起请求与活动窗口的展开、筛选和排序。`sent_calendar_rows` 是给订阅者准备的行数，`response_ns` 只计应用层整理响应。独立日历仍要序列化全部命中项。
- `dropped` 丢弃已送给前台的提示，核对会话保留的路径。`rescan` 显式注入失去连续性的信号，验证稳定重读及未变文档复用。`smoke overflow` 另外填满真实内核队列，独立确认溢出标志，分开检查先读和先写两条恢复路径。

## 从一次小规模核对开始

在 Linux 完整检出的根目录用 Bash、jq、最新 Rust stable 和主机默认构建目标。保留检出，示例按编译时的清单目录找 `tests/fixtures`，只搬程序或使用精简构建源码包会缺输入。换检出后请重新构建。进程使用临时目录，`TMPDIR` 决定实际存储设备，选短的绝对路径以便建立本地 socket。

按[开发指南](../CONTRIBUTING.md#在本地运行)记录代码提交与锁文件。以下子进程在出错时立即停止，只在最后打印核对通过。单图对照应具有相同的样本、操作、响应摘要、节点数、边数和帧数。多视图对本例固定的 `synthetic-128` 输入逐一检查四种模式，每组 35 条，末两条是翻边和回响。常驻服务要覆盖五种操作与每种操作的三组读取者。

```bash
(
  set -euo pipefail
  unset MCB_SESSION MCB_VAULT
  export TMPDIR=/tmp
  out=$(mktemp -d /tmp/tmp.XXXXXXXXXX)
  printf '结果目录 %s\n' "$out"
  cargo +stable test --locked -p mcbtodo-vault --test session --test watch
  cargo +stable test --locked -p mcbtodo-application --test vault_stages --test concurrent_views
  cargo +stable build --locked --release -p mcbtodo --example vault_stages --example vault_views
  cargo +stable build --locked --release -p mcbtodo --bin mcbtodo -p mcbtodo-daemon --example daemon_views
  bin=$(cargo +stable metadata --locked --no-deps --format-version 1 | jq -er '.target_directory + "/release"')
  "$bin/examples/vault_stages" 1 snapshot > "$out/snapshot.jsonl"
  "$bin/examples/vault_stages" 1 live > "$out/live.jsonl"
  for mode in snapshot live; do
    test -s "$out/$mode.jsonl"
    jq -c '[.fixture,.case,.wire_sha256,.nodes,.edges,.frames]' "$out/$mode.jsonl" > "$out/$mode.rows"
  done
  cmp "$out/snapshot.rows" "$out/live.rows"
  "$bin/examples/vault_views" 1 all synthetic-128 > "$out/views.jsonl"
  jq -se 'group_by(.mode) | map(.[0].mode) == ["delta","independent","shared","verified_delta"]
    and all(.[]; length==35 and all(.[]; .fixture=="synthetic-128" and .trial==0) and
      .[0].case=="cold" and .[-2].case=="app_edge_flip" and .[-1].case=="edge_flip_echo")' "$out/views.jsonl"
  "$bin/examples/daemon_views" "$bin/mcbtodo" 2 128 1 > "$out/daemon.jsonl"
  jq -se 'group_by(.case) | map(.[0].case) == ["external","quiet","replay","reset","write"]
    and all(.[]; map(.readers) | sort == [1,4,8])' "$out/daemon.jsonl"
  printf '核对通过 %s\n' "$out"
)
```

若没有打印「核对通过」，保留失败命令和原输出，换新目录重测。已写出的部分 JSON 行不能用来比较时间。若报 `graph_builds == 1`，见[旧示例的计数差异](vault-plans.md#如何读旧实验与复现)。不要把后续程序成功当作本项通过。

2026-12-18 在 Linux AArch64、Rust 1.100.1、tmpfs 上使用 0.2.3 时，两种单图模式各返回 78 条，逐条核对夹具、操作、响应 SHA-256、节点数、边数和帧数，全部一致。多视图与 Daemon 示例分别输出 140、15 条。这是那次运行记录，当前小样按本版的固定输入和场景检查，旧总数不作为其他输入或版本的验收条件。

首轮用于检查输出。正式比较要在同一设备上交错运行多轮，分别保留冷启动与稳态结果。不能把 tmpfs 的同步时间当作 Btrfs 结果。下列实验默认由普通测试跳过。

```sh
MCBTODO_CAPTURE_SIZES=128,1024 MCBTODO_CAPTURE_SAMPLES=4 MCBTODO_CAPTURE_ROUNDS=2 \
  cargo xtask bench capture
cargo xtask bench recovery
cargo xtask bench runtime
```

## 读懂结果

[CaptureTimings](../crates/vault/src/coverage.rs)和 [GraphTimings](../crates/application/src/meros_graph.rs)的 `_ns` 字段以纳秒计。捕获总时长包含内部阶段。锁内固定观察的成本可能同时计入 `write_ns` 与 `capture_ns`。各阶段中位数也不能直接相加。

| 先看什么 | 何时需要继续拆分 |
| --- | --- |
| `owner_wait_ns` 与 `write_ns` | 排队占比大时先看慢作业和同分区串行，检查是否有重复请求能合法共享 |
| `scans`、`metadata_checks`、`directory_checks`、`path_reads` | 即使只重读一个文件，开放模式仍可能核对全部已知文件元数据。对照[预检边界](vault-capture.md) |
| `parsed`、`reused_edits`、`validation_ns`、`graph_builds` | 只改正文却大量重新解析，先查缓存和修订匹配。成员变化、跨类型校验、基线失效或旧快照仍被持有时可能需要完整验证 |
| `mapping_ns`、`update_ns`、`blocked_rechecks`、`topology_rebuilt` | 先分开看映射、Store 提交和后继重算，再决定是否调整[物化关系](meros-integration.md) |
| `daily_ns`、`outline_ns`、`calendar_ns`、`reminders_ns`、`response_ns` | 比较窗口大小、重置和补丁。协议编码、进程启动和用户看到的画面另测 |

复测报告至少写清版本、文件系统、样本规模、预热与有效次数、操作对应的文档及边数、是否触发回退。涉及发布时还要比较事件顺序、目录同步和重启后的状态。[历史实验目录](archive/README.md)按阶段列出了原始样本与当时的局限。

<a name="覆盖与切换结果"></a><a name="比较方法"></a><a name="大图完成一次的成本"></a><a name="变更范围与代价"></a>
<a name="只更新状态的收益"></a><a name="如何进一步接近变化量"></a>

[按原章节标题查阅历史全文](archive/vault-stages.md) · [工程历史目录](archive/README.md)
