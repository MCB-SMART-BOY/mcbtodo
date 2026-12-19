# §18 Case 2 科研项目验收

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2)。当前复测见[工程手册](../../docs/engineering.md)。

2026-11-29 在 Linux AArch64、Bun 1.4.5 上验证，应用候选为 #55 的
`d86fb86530df2a21c259f31b3e8ff4241cf05d67`。两次复跑使用 #55 已构建的 CLI
与 Daemon，二进制摘要与其构建留档相符。证据版本由包含本报告的提交标识，
`raw/SHA256SUMS` 固定归档内容。见[候选构建命令](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/candidate-build.command)、
[二进制清单](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/candidate-binaries.sha256)及[证据校验清单](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/SHA256SUMS)。

## 离线复跑

从仓库根目录执行。已有同一 SHA 的三个二进制时，直接把 `bin_dir` 指向其目录。
离线构建使用本机已缓存的 Cargo 依赖。

```sh
CARGO_BUILD_JOBS=2 nice -n 10 cargo build --locked --offline \
  -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
bin_dir="$PWD/target/debug"
case2_capture="$(mktemp -d /var/tmp/mcbtodo-case2.XXXXXXXX)"
bun evidence/research-project-case2/replay.mjs "$bin_dir" "$case2_capture/replay"
```

复跑器为 Linux CLI 与本地 Daemon 各准备临时 HOME、默认 Vault 和 Unix socket。
两个重建依次进行，每个启动一个 Worker slot。应用操作均走公开入口，复跑器
只读取 Vault 文件用于计算摘要，并设置隔离 HOME 内的 Daemon 时区。复跑退出
时删除临时工作区，保留指定输出目录中的命令记录、前后两段 Daemon 日志、
摘要及实验报告。种子与固定预期见 [fixture](../../tests/fixtures/research-project-case2/README.md)。

## 两次重建

| SHA-256 | rebuild-a | rebuild-b |
| --- | --- | --- |
| 5 份输入的路径和摘要清单 | `d0b0b6a504d87098c2d3a4d939610f133687ddcbfdd393d35baa9575fe25b903` | 同 A |
| 规范化结果 | `3bdeb83518b052662b43020afe1c45fcd6f48173d3e78d1cba37d6a7b573e891` | 同 A |
| Workflow 历史下载的 310 字节 Markdown | `4689a58ca713bc89ad18a0986512603966036d8d13b18feb534f4699a401969a` | 同 A |
| 最终 Vault 文件清单 | `cfd36e3282c113379fb154d7e40634495b6d3429ddc021826690035ecf83555c` | `2a764bb2bad78c3bd2576faa216811d1569517ac62afe211c57b731761203395` |

每次独立生成 `input.json`、`measurements.csv`、`busy.ics`、`experiment-report.md`
和 `graph.yaml`。三个合成样本的信号比均为 2，报告记录 3/3 通过及 CSV 摘要。
脚本生成报告文字，实际 Workflow 执行 `report.create` 发布该文字。两次均从
Workflow 历史下载内容，并核对 Run UUID、发布 revision、节点、步骤、成功状态、
媒体类型、长度和 SHA-256。

固定字段清单在 `input.json` 的 `stable_fields`。它覆盖 Project 标题与层级，
WorkItem 项目、父项、深度、来源、状态、阻塞及直接依赖、估时与计划，Calendar
事件及忙闲，Focus 目标和会话状态、Workflow Run 与产物元数据及 Evidence 回引用。
运行时分配的 12 个 UUID 在各自运行中逐项核对，比较时替换为别名。iCalendar 导入
从固定 UID 导出的事件 UUID 在两次运行中相同。运行时日期、实际 Focus 秒数与
文件 revision 在各自运行中核对，文件过滤和规范化规则由复跑器执行。最终 Vault
保留各自 UUID，因此摘要不同。见[比较](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/comparison.json)、
[重建 A](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/rebuild-a/summary.json)和[重建 B](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/rebuild-b/summary.json)。

## 公开入口实测

| 旅程 | 实测结果 |
| --- | --- |
| 创建与拆分 | `vault create-project` 创建两个 Project，`vault create-work-item` 创建六个原生 WorkItem。`study` 下 `program → method → analysis` 深度为 1 → 2 → 3。检查全部标题、项目 UUID、父 UUID、深度与来源，MCP `list_projects` 与 Daemon Outline 也读到两个 Project。 |
| 跨项目依赖 | `vault add-work-item-dependency` 建立 `calibrate → analysis → replicate`。`analysis` 起初就绪，添加依赖后被 `calibrate` 阻塞。`vault set-work-item-status` 完成 `calibrate` 后，`analysis` 保留该边并恢复就绪，`replicate` 仍被 `analysis` 阻塞。 |
| 计划与忙闲 | `calendar import-ical` 导入 10:00–11:00 忙事件，`vault set-work-item-plan` 给 `analysis` 设置 2026-11-10 09:00–10:00（`America/New_York`）。Calendar 将该计划显示为同一 UUID 的 Busy 块，CLI 本地与 Daemon 日视图一致。旧 WorkUnit 的 13:30–14:00 Free 块保持 `busy: false`。 |
| Focus | `timer start --unit ANALYSIS_UUID` 拒绝原生对象。对旧 WorkUnit 执行 `timer start` 和 `timer stop` 成功，两次各实录 1 秒。每日报告均读取同一目标、1 个会话及 0 个待复核会话。启动、停止和重启回读核对同一 Session UUID。 |
| Workflow 与 Evidence | `workflow publish/run/inspect/trace/artifact` 实际运行并读取 `report` 节点的 Markdown。`vault complete --unit ANALYSIS_UUID --evidence RUN_UUID:0` 拒绝原生对象，其 Evidence 读回为空。对旧 WorkUnit 通过 `vault bind-workflow` 绑定发布 revision，`vault complete --unit LEGACY_UUID --evidence RUN_UUID:0` 记录 Evidence 并完成。用相同引用重复执行退出 `0`，仍只有一条 Evidence 且 Vault 内容未变。 |
| 重启回读 | 重新启动同一隔离 Daemon 后，Project、原生父子关系与依赖、计划、Calendar、旧版 Focus、Workflow 和 Evidence 均读回相同结果。重启前后 Vault 文件清单相同。 |

两次均捕获以下退出结果，且每项操作前后的 Vault 路径及文件字节摘要清单相等。
含 UUID 的原始诊断和各步骤 SHA-256 在日志及 `summary.json` 的 `vault_checks` 中。

| 操作 | CLI 退出码 | 诊断或读回 |
| --- | ---: | --- |
| 给 `calibrate` 加反向依赖 | 1 | `dependency cycle (including self-dependencies)` |
| 用加边前的 revision 删除 `analysis` 依赖 | 1 | `Revision changed` |
| 用计划写入前的 revision 改写 `analysis` 的计划 | 1 | `Revision changed` |
| 用旧版 `create-time-block --unit` 指定原生 UUID | 1 | `work unit … was not found` |
| 用 `timer start --unit` 指定原生 UUID | 1 | `no work unit with ID … in the vault` |
| 用旧版 `complete --unit --evidence` 指定原生 UUID | 1 | `no work unit with ID … in the vault` |
| 给旧 WorkUnit 关联 `RUN_UUID:99` | 1 | `No recorded step at index 99` |
| 重复记录 `RUN_UUID:0` 到旧 WorkUnit | 0 | 同 revision、同一条 Evidence |

## 复用验证与原始日志

以下命令中的 `$bin_dir` 在实测时指向同机 `../phase2-joint-acceptance/target/debug`。
Cargo 检查使用本地缓存、`CARGO_BUILD_JOBS=2` 和较低进程优先级。完整退出码见
[gates.tsv](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/gates.tsv)。

| 检查 | 命令 | 退出码 | 日志 |
| --- | --- | ---: | --- |
| Case 2 | `bun evidence/research-project-case2/replay.mjs "$bin_dir" "$case2_capture/replay"` | 0 | [启动命令](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/replay.command) · A 命令（原始路径，当前检出不含该文件）`raw/rebuild-a/commands.log.gz` · B 命令（原始路径，当前检出不含该文件）`raw/rebuild-b/commands.log.gz` |
| #43 双路依赖 | `env TMPDIR=/tmp bun evidence/native-workitem-dependencies/verify.mjs "$case2_capture/dep-43" "$bin_dir"` | 0 | [启动命令](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/dep-43.command) · 命令与 PTY（原始路径，当前检出不含该文件）`raw/dep-43.tar.gz` |
| #42 调度样本 | `setsid -w bun ../phase4-time-management-preflight/evidence/phase4-time-management-preflight/verify-v1.mjs "$bin_dir/mcbtodo" base "$bin_dir/mcbtodo-daemon"` | 0 | [命令](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/phase4.command) · [脚本摘要](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/phase4-input.sha256) · [输出](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/phase4.log) |
| 固定 Workflow History | `setsid -w cargo xtask smoke-workflow-history --bin-dir "$bin_dir" --baseline-bin-dir ../phase0-e2e-baseline/target/debug` | 0 | [命令](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/workflow-history.command) · [输出](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/workflow-history.log) |
| 全量检查 | `RUST_TEST_THREADS=2 cargo xtask check` | 1 | 首次输出（原始路径，当前检出不含该文件）`raw/xtask-check.log.gz` |
| Vault 失败例单跑 | `cargo test --locked -p mcbtodo-vault migration_reports_io_failure_and_rolls_back_the_partial_batch -- --nocapture` | 0 | 输出（原始路径，当前检出不含该文件）`raw/migration-isolated.log.gz` |
| Vault library 常规并行复跑 | `cargo test --locked -p mcbtodo-vault --lib` | 0 | 输出（原始路径，当前检出不含该文件）`raw/vault-lib-normal.log.gz` |
| 全量串行复跑 | `RUST_TEST_THREADS=1 cargo xtask check` | 0 | 复跑输出（原始路径，当前检出不含该文件）`raw/xtask-check-serial.log.gz` |
| Agent 注册表 | `cargo xtask agent validate` | 0 | [输出](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/agent-validate.log) |
| 示例 Vault | `mcbtodo --vault "$example_copy" --timezone Asia/Shanghai validate`，临时 HOME 与示例副本 | 0 | [命令与输出](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/example-validate.log) |
| diff 检查 | `git diff --check` 与 `git diff --cached --check` | 0 | [输出](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2/raw/diff-check.log) |

#43 的 `explicit-vault` 与 `default-daemon` 都通过。#42 通过了时区、占用、计划
revision 和旧版 Focus 检查，并复现基线允许重叠的两个审批都提交。#42 脚本来自
同机预检工作树，Case 2 的独立复跑只依赖本仓库 fixture 和基线二进制。固定 Workflow
History 读取了历史 Run、旧 WorkUnit Evidence、完成状态和待审批提案。

两次复跑的前台 Daemon 均由脚本发送 `SIGTERM` 停止，进程退出码 `143` 记在命令
日志中。Daemon 的独立标准输出和标准错误捕获为空。

首次全量检查在现有 `migration_reports_io_failure_and_rolls_back_the_partial_batch`
测试的 `crates/vault/src/migration.rs:847` 断言失败。该断言要求错误包含事务 UUID。
单测重试通过，Vault library 常规并行运行 38/38 通过，串行全量通过 820 项。
保留首次失败日志供后续排查。

```sh
(cd evidence/research-project-case2/raw && sha256sum -c SHA256SUMS)
gzip -dc evidence/research-project-case2/raw/rebuild-a/commands.log.gz
tar -tzf evidence/research-project-case2/raw/dep-43.tar.gz
```

## 联合候选接入

Phase 4 仍需证明多独立块、提交时冲突复核和原生 Focus 绑定同一个 `analysis`
UUID。#44 仍需证明用应用入口给该 UUID 追加可追溯到 Run、节点及摘要的 Artifact，
并覆盖非法来源、重复追加、旧 revision、持久化失败及重启回读。给
`task_14875a16b2e3`、`task_dbcd4a29a945` 和 `task_1329945cae34` 的输入与判据
见[联合候选接入断言](joint-candidate.md)。
