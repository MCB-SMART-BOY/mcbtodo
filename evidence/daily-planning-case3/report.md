# Orca #66 · §18 Case 3 每日自动规划

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/daily-planning-case3)。当前复测见[工程手册](../../docs/engineering.md)。

2026 年 11 月 29 日。Orca 隔离工作树 `daily-planning-case3` 从 Phase 4 排程领域提交 `b1a4e1d9303047fa87a02f7e8bdff6c23add1dfd` 起步。复跑器用 `git rev-parse` 核对该提交，在短路径下用 `git archive` 解包并构建 `mcbtodo` 和 `mcbtodo-daemon`。交付范围为本证据目录。

样本依据路线图 §7、§17 Phase 4 和 §18 Case 3，沿用 Orca #42 归档 `expected.md` 的纽约时钟、`RunOnce` 和本地日期发生键，以及 `report.md` 的 CLI/MCP 查询与审批接缝。Vault、工作流和改动文件均为合成输入。发生键按 `[workspace UUID, schedule UUID, 原计划本地日期]` 记录，3 月 8 日是 `["71000000-0000-4000-8000-000000000302","71000000-0000-4000-8000-000000000301","2026-03-08"]`。

## 六步断言与实测入口

| 步骤 | 固定提交的实测结果 | 产品验收待接入 |
| --- | --- | --- |
| 1. 每日纽约 08:00 | 真实 CLI `workflow publish` 发布合成 report graph。临时源码归档内的测试探针调用现有 `Runtime::handle(AddSchedule)`、`Runtime::tick`、`Scheduler::with_clock` 和 SQLite `RunStore`。到点前没有 run，到点有一个，重复 tick 及关闭并重开 Runtime 保持 run ID 和数量。三组 UTC 时刻和补跑记录见下方。 | 把相同 clock occurrence 投递给 Case 3 计划生成，持久化业务发生键。 |
| 2. 查询当前任务 | 用第 1 步观测到的 `2026-03-08T12:00:00Z` 作为 `as_of`。`query --query-json ... --as-of ... --json`、`query --daemon`、MCP `query_work_items` 返回一致。过滤为 `open AND ready AND tag=case3 AND estimated_minutes=60`，排除同标签同估时的已完成对照，唯一命中原生 `todo` WorkItem。 | 由计划服务消费共享 WorkItem 查询结果和目标 revision。 |
| 3. 查询可用时间 | CLI `calendar --date ... --json`、`calendar --daemon`、MCP `calendar_day` 观测到同一个 Busy Event。探针读取同样的合成 Vault，用 `Vault::calendar` 构建样本 `ScheduleSnapshot`，调用领域 `availability` 和 `find_slots`。`[09:00,11:00)` 减 Busy `[09:00,10:00)` 得唯一可用区间 `[10:00,11:00)`，60 分钟，时区 `America/New_York`，偏移 `-04:00`。 | 产品层把工作配置和完整占用快照投影到共享 Availability 查询并对外暴露。 |
| 4. 生成计划提案 | `find_slots` 返回一个 slot，探针以这个结果和真实目标 revision 构造固定 `CandidateBlock`，来源 `scheduler`。原生候选准备的 Vault 清单一致。真实 MCP `propose_create_time_block` 拒绝这个原生目标。 | 由实际 08:00 触发创建原生 `Pending` 提案，审阅绑定发生键、目标 revision、slot 及独立块 UUID。复验两处持久化崩溃边界。 |
| 5. 用户确认 | 在独立的 legacy 对照 Vault 中，MCP `list_work_units` 提供 revision，`propose_create_time_block` 用同一 request UUID 重复入队后 CLI `proposal list` 中只有一条。`proposal show` 返回同一窗口和 revision。PTY `proposal apply` 输入 `no` 返回 1，随后 `proposal reject` 得到 `rejected`。独立的 stale 副本在审阅后修改目标正文，`apply` 返回 1，队列仍 Pending。拒绝、未确认和 stale 均保持相应审批前业务文件字节。 | 为原生计划提供真实审阅、拒绝与确认入口。批准进入 Vault 写锁后重读 revision 和占用，拒绝时整批零写入。 |
| 6. 发布独立 TimeBlock | 净空分支的真实旧审批发布一个嵌入块，CLI 回读块以 owner UUID 标识，重复确认返回原文档 ID，Vault 清单保持。新增 Busy 对照 `[10:15,10:30)` 保持 owner revision，却被旧审批接受。原生领域探针实际对净空、stale 与新增 Busy 三份快照调用 `verify_commit_under_lock`，分别得到通过、仅 stale、仅占用冲突。探针执行纯验证。 | 写入独立块并按其 UUID 回读。以产品写锁、事务和真实拒绝回执验证占用冲突无部分写入。重放 tick、审批及重启后只保留该日本地键的一个提案和一个独立块。 |

选中 WorkItem UUID `71000000-0000-4000-8000-000000000303`，原生 Markdown SHA-256 revision `d6165e3ef0159df20101c3ace824dcb807bd2b4a69bf19bfe7fbc6430e843cf5`。Busy Event UUID `71000000-0000-4000-8000-000000000304`，占用冲突对照 UUID 尾段 `0305`，领域候选块 UUID 尾段 `0306`。新产品可以分配自己的独立块 UUID，验收绑定到第一次审阅观察到的值。

| 样本 | 纽约本地发生 | 实测 UTC |
| --- | --- | --- |
| 春季 | 2026-03-07 和 2026-03-08 各 08:00 | `2026-03-07T13:00:00Z`、`2026-03-08T12:00:00Z` |
| 秋季 | 2026-10-31 和 2026-11-01 各 08:00 | `2026-10-31T12:00:00Z`、`2026-11-01T13:00:00Z` |
| `RunOnce` | 3 月 6 日 08:00 消费，08:01 停止，3 月 8 日 10:00 重开 | 保留 `2026-03-06T13:00:00Z`，只补 `2026-03-08T12:00:00Z`。`missed_occurrences=2`，下一次 `2026-03-09T12:00:00Z`。真实 run UUID 及始末行见 `CASE3_RAW_RUNS`。 |

## 离线复跑及证据

从仓库根目录执行。需要 Git、tar、Bun、Rust/Cargo、已缓存的锁定依赖和 Linux util-linux `script`。目标目录必须尚不存在。

```bash
bun evidence/daily-planning-case3/verify.mjs /tmp/c3-final
cmp /tmp/c3-final/a.manifest.json /tmp/c3-final/b.manifest.json
sha256sum /tmp/c3-final/{a,b}.manifest.json
```

可设置 `CASE3_TARGET_DIR` 复用 Cargo 构建缓存。每次复跑单独解包固定提交，产物以 `cargo build --locked --offline -p mcbtodo -p mcbtodo-daemon` 生成。构建完成后仅向归档的 daemon test 模块加入 `probe.rs` 并运行 `cargo test --locked --offline -p mcbtodo-daemon runtime::case3_probe::case3_fixture_probe -- --exact --nocapture`。探针使用既有 `#[cfg(test)]` 时钟。实际 IPC 子进程使用真实二进制入口和 wall clock，在另外的 home 中只查询。固定时钟测试、SQLite、配置、每个审批分支和 IPC socket 都位于同一短路径临时目录下的不同 home 中，且 A/B 从各自空目录重建。`verify.mjs` 退出时清理临时目录。

两份清单按相对路径、字节数与 SHA-256 记录 Vault 业务文件，只排除 `.mcbtodo-vault.lock`。清单包含可比较的查询、领域结果和审批对照，原始命令日志保留随机 run UUID、临时路径、命令退出码、信号、stdout、stderr 和 MCP stdin。归档 tar 以长度和 SHA-256 记录。实验 Vault、数据库和 socket 不进入提交。

| 校验 | 实测 |
| --- | --- |
| 两份重建 | `verify.mjs` 退出 0，清单逐字节一致，SHA-256 `01f6c390ed3e2043cb6f5c080a2a4190aba3bd4026ecdac365110e2a1ee963a7`。 |
| 仓库校验 | `cargo xtask agent validate`、`cargo xtask check` 和 `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` 均退出 0。 |

原始日志和清单位于 `results/`。通过 `cd evidence/daily-planning-case3/results && sha256sum -c sha256sums.txt` 核对归档。

## 后续任务接缝

- **Phase 4 提案 `task_fd6e0bfcdf7c`**。从 `case.json` 加载查询、时间、发生键及 expected span，从 `vault/` 独立复制各分支。预览时把 WorkItem revision、发生键和独立块 UUID 绑定到所审阅的提案。复用 `changes/conflict.md` 在审阅后、确认完成前加入新 Busy Event，保留原目标 revision，记录锁内重读、冲突来源及零部分写入。stale 分支仅追加目标正文，保存编辑后、确认前的字节清单。作成功、拒绝、stale、占用冲突四个独立场景。审批回执和 Calendar/TimeBlock 读回均应提供同一独立块 ID。原生审批通了以后仍可用旧入口复现本基线反例。
- **Phase 6 事件 `task_a7226fe3ffab`**。复用 `clock.yaml`、`probe.rs` 的固定时钟和三组 SQLite reopen 验证。在 runtime 或事件消费者处记录 `scheduled_at` 与执行时刻的区别，按计划本地日期生成键。保留 occurrence 到持久化业务提案、再到消费确认的原始回执。分别在提案写入前及提案写入后但消费标记前中止，重启重送，两路都应读到一个相同键的 Pending 提案和零块。后一路应复用首次持久化的提案 ID。
- **最终验收 `task_1329945cae34`**。先复跑固定 SHA 基线，再以将要验收的产品 SHA 执行实际候选适配器。`accept-candidate.mjs` 导出 `acceptCandidate(observed)`，也接受 `bun evidence/daily-planning-case3/accept-candidate.mjs <observations.json>`。由适配器把产品原始输出归一到 `clock`、`query`、`availability`、`preview`、`approval`、`publication` 六段，字段以断言代码为准。`proposals` 按实际发生键读回，`blocks` 按实际独立块读回。每个 `vault` 比较使用相对路径、长度和字节哈希。适配器须保存真实命令、退出码和原始回执，验证产品实例之间的状态及实际发布文件。故障注入及产品入口由后续产品任务接入，候选校验在本次基线上未执行正向路径。
