# Runtime & Application Phase 1 联合验收

**固定候选 `857c7993e28795c1f5d449c624d68e070dcc7355` 通过本机 Phase 1 验收。** 2026 年 11 月 25 日在 Linux AArch64 上完成 workspace 检查、历史状态升级、从打包产物运行的 dev/release sandbox smoke、Vault 旅程和 Reminder 崩溃恢复。workspace 共通过 745 项测试，失败和忽略均为 0。macOS ARM64、Windows x86_64 和 Linux x86_64 完成 portable 范围交叉编译检查。Phase 8 原生平台验收按协调要求暂缓。[退出码](exit-codes.tsv) · [环境与提交检查](logs/ancestry.log)

## 固定基线与职责所有权

本工作树的 `HEAD` 是 WorkspaceService 候选。本地 `main` 和本地记录的 `origin/main` 均指向旧基线 `a429008d03c11e425aaf3b9b6039a5a93baa5244`。逐项核对 commit parent，并用 `git merge-base --is-ancestor` 验证两段 Runtime 祖先关系。[提交链与差异](logs/ancestry.log)

| 提交（旧至新） | 归属 |
| --- | --- |
| `a429008d03c11e425aaf3b9b6039a5a93baa5244` | 用于生成旧进程持久化状态的基线 |
| `cf7c89cf11ed30da95a7db3260cf841f3da0489b` | 历史 fixture，固定快照格式 V1 和编译语义 V1 的兼容性断言 |
| `100794459551e92c3f421f953a22c93406214baf` | 跨 CLI、MCP、TUI 的 Inbox Vault 旅程 |
| `5c516482dde1f196ae536baa1ebad365e84badde` | WorkerSupervisor |
| `9c04995fb905c780e35571b5bec3f61ce3330d07` | Scheduler，直接继承 WorkerSupervisor |
| `857c7993e28795c1f5d449c624d68e070dcc7355` | WorkspaceService，直接继承 Scheduler |

| 所有者 | 职责 |
| --- | --- |
| **WorkerSupervisor** | 通过 `ProcessLauncher` 管理 Script 与 Agent 共用的 1–4 个进程槽。控制 Prepare/Ready/Start、帧的 Attempt 身份、单调时间 deadline、Cancel、退出回收和结果 drain。来源为 [`worker_supervisor.rs`](../../apps/mcbtodo-daemon/src/worker_supervisor.rs)。 |
| **Scheduler** | 依据壁钟、到期时间、可用容量和发布 Revision 的计划，每轮选择一个可推进项。使用 32 行 keyset page、`(due_ms, rowid)` 游标及冻结插入水位，轮转 Host/Script/Agent，饱和时使用独立 Host 游标。时钟事件由它调用队列端口，持久化由队列实现。来源为 [`scheduler.rs`](../../apps/mcbtodo-daemon/src/scheduler.rs) 和 [`schedule_store.rs`](../../crates/storage-sqlite/src/schedule_store.rs)。 |
| **WorkspaceService** | 在首次加载前注册 watcher，拥有默认 Vault 路径、最近有效快照、由 Application 投影的 Reminder 定义及其 generation。无效编辑及修复均更新 `VaultWatch` 的 UUID，只有成功加载才替换快照并推进有效 generation。IPC 查询读取当前 Markdown 以支持 read-after-write。来源为 [`workspace_service.rs`](../../apps/mcbtodo-daemon/src/workspace_service.rs)。 |
| **Runtime 与 SQLite** | Runtime 校验授权、持久化 claim/`mark_started` 后释放 Start、校验结果并提交确定或未知的结果。SQLite 在事务中校验 Attempt/run/revision/node/epoch/预期步数，负责 Agent 原子 reserve+claim、预算结算、trace 和 artifact。依赖扇出与源 run 成功状态及通知同事务。CompletionPoller 与存储负责投递 receipt、run 和 cursor 的原子写入及去重。来源为 [`runtime.rs`](../../apps/mcbtodo-daemon/src/runtime.rs) 和 [`run_store.rs`](../../crates/storage-sqlite/src/run_store.rs)。 |
| **Daemon 循环与 Reminder** | 每轮按 timer checkpoint → Worker 与事件投递 → Vault reload → pending admission → Reminder → IPC → Workflow 桌面通知推进。ReminderPoller 用 generation 丢弃陈旧扫描结果，Inbox 和 delivery outbox 负责崩溃恢复。来源为 [`server.rs`](../../apps/mcbtodo-daemon/src/server.rs) 和 [`notifications/reminders.rs`](../../apps/mcbtodo-daemon/src/notifications/reminders.rs)。 |

三项抽取提交保持现有 Workflow DSL 和 IPC。相对旅程提交 `1007944`，`crates/workflow`、`crates/protocol`、`crates/application`、CLI/Worker/TUI/client 与 `Cargo.lock` 无差异。相对旧基线 `a429008`，`crates/protocol` 无差异。历史用例另外验证了抽取前引入的 V1 语义 guard。[差异检查](logs/ancestry.log)

## 历史 fixture 和 Vault 旅程

从 `git archive` 导出 `a429008`，锁定构建旧 CLI、Daemon、Worker。历史 smoke 用旧 Daemon 在临时 HOME 内创建真实 SQLite 状态，新 Daemon 从同一 HOME 接续，再用备份恢复目录重启。比较使用 fixture 的 `observed.json`、发布快照和报告 artifact。[旧版本构建](logs/baseline-build.log) · [旧二进制哈希](logs/baseline-binaries.log) · [fixture 值](logs/fixture.log) · [升级运行](logs/historical-upgrade.log)

| 对照项 | 实测结果 |
| --- | --- |
| Revision | 文件 SHA-256 与 ID `8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9` 一致。重复发布字节稳定，追加一个空格后发布和绑定均拒绝且未写。移除源码后仍可从发布快照恢复。 |
| Waiting 前缀 | Run `40000000-0000-4000-8000-000000000031` 在 `review` 等待。旧进程与新进程的完整 summary、approval token、已提交的第 0 步 trace 及 artifact 元信息一致。 |
| 终态与步骤 | 相同 run 和 Revision 达到 `succeeded`，六个步骤逐项等于 golden。`0 prepare` 成功、`1 review` 批准、`2 declined` 跳过、`3 judge` 为 true、`4 incomplete` 跳过、`5 report` 成功。第 5 步报告 bytes 与 fixture 相等，提交第 2 步作为 Evidence 被拒绝且无写入。 |
| Vault、事件与提议 | WorkUnit 保留 Revision 绑定、第 5 步 Evidence 和 completed 状态。Completion Event 的 sequence `1`、observed revision 及稳定字段与 golden 一致。运行时生成的事件 ID、时间和设备 ID 在备份前后随完整日志逐字比较。MCP deadline 提议 `40000000-0000-4000-8000-000000000032` 保持 pending，提交不改 WorkUnit。恢复后重提保持相同 ID，重发 enqueue 返回原终态和 trace。 |

独立 Vault 旅程覆盖 CLI Inbox capture/list、MCP 幂等投递和 TUI 审阅。Inbox `60000000-0000-4000-8000-000000000021` 保留原始内容和身份，批准创建 Task `066286fa-8aac-5a97-8d11-9567a6c2fb99`，重复投递返回相同回执。第二项旧 Revision 提议触发明确冲突，Markdown 与提议队列都保持批准后的状态。备份恢复逐字比较 Vault 文件，并复核投影、提议回执及 TUI 重开。[Vault 旅程](logs/vault-journey.log) · [旅程断言](../../xtask/src/smoke/vault_journey.rs)

## 运行时回归

| 验收项 | 检查与结果 |
| --- | --- |
| 依赖与 Completion Event 去重 | 固定二进制 smoke 运行依赖链跨重启和 Completion 本地事件投递。同 ID enqueue 返回已有 run，依赖子 run 与 Completion 触发 run 未增加。workspace 的 `failed_fanout_rolls_back_source_success_children_and_notification` 和 `delivery_rolls_back_receipt_run_and_cursor_and_deduplicates_replayed_event` 验证事务回滚与重放。另覆盖批次分页、导入事件过滤、cutoff 和日志读取错误时不前移 cursor。 [workspace](logs/workspace.log) · [固定二进制](logs/fixed-sandbox.log) |
| Host 推进及 Script/Agent 容量 | `full_slot_admits_only_host_across_pages_and_poll_release_admits_one_worker` 填满槽后跨两个整页寻找 Host，审批进入 Waiting。Blocked Script/Agent 保持 Pending、无 Attempt、Agent 不消耗预算。释放后只接纳容量允许的 Worker。轮转测试覆盖 Host backlog 和饱和轮次。两槽 Agent 测试覆盖独立取消及第三项保持 Pending。默认 1 槽、配置和 CLI 优先级也有测试。 [workspace](logs/workspace.log) |
| 重启后的 Attempt 栅栏 | `restart_fences_both_started_workers_and_preserves_pending_work` 和 `worker_attempt_epochs_increase_and_restart_invalidates_uncertain_work` 覆盖旧 epoch 失效、已开始工作进入 `outcome_unknown`、未开始工作保持可调度。固定二进制 smoke 覆盖 SIGKILL 和已发生外部效果后的崩溃，两条受试的 stdio run 均记录 `outcome_unknown`，未自动重放。 [workspace](logs/workspace.log) · [release smoke](logs/release-sandbox.log) |
| 耗尽、超时和取消 | Agent 调用预算跨节点和重启累计，第五次在四次上限后拒绝，精确输出字节上限允许而溢出被栅定。startup 不读 Prepare、执行期限包含 Start 投递、Script 不响应 Cancel、Agent deadline、late result 或 drain 中取消等均有覆盖。Bash/Nushell 与 mock Agent 在 sandbox 二进制旅程中运行。 [workspace](logs/workspace.log) · [固定二进制](logs/fixed-sandbox.log) |
| 无效 Vault 快照 | `vault_watcher_only_replaces_the_published_snapshot_after_valid_changes` 验证 invalid 保留有效 generation 并发出变更，修复后发布新快照。真实临时 Daemon 测试覆盖无效编辑期间不发布其中的新 Reminder，修复并移动文件后 IPC 返回新源路径且后续 Reminder 继续推进。smoke 日志中的无效前置元数据报错和 IPC Broken pipe 出现在故障路径，最终退出 0。 [workspace](logs/workspace.log) · [固定二进制](logs/fixed-sandbox.log) |
| Reminder 崩溃恢复 | 实际启动打包 Daemon 和临时 `notify-send`，用只读 SQLite 确认一个 Inbox ID、`in_flight`、attempt 1 后 SIGKILL 整个测试进程组。重启后同一 ID 为 `delivered`、attempt 2、lease 清空。再次重启后调用数仍为 2。Inbox 去重与外部 helper 可能重试同时成立。workspace 另覆盖最后一次投递被打断后转 `failed`，以及 ACK 存储失败时原进程重试写入而不重调 helper。 [崩溃恢复日志](logs/reminder-crash.log) · [复现脚本](reminder-crash.py) · [workspace](logs/workspace.log) |

## 命令、退出码和平台

[执行脚本](run-checks.sh) 保留命令和环境设置。各日志首行 `command:` 保留实际参数，末行 `exit=` 保留实际退出码。[退出码表](exit-codes.tsv) 有两条退出 0 的独立 Vault 旅程记录，链接保留其中一次完整输出。首次 workspace 编译发现继承了桌面会话环境后主动中止，退出 143。清除 `DBUS_SESSION_BUS_ADDRESS`、`WAYLAND_DISPLAY`、`DISPLAY` 和 `XDG_RUNTIME_DIR` 后完整重跑通过。[中止记录](logs/workspace-initial-interrupted.log) · [完整重跑](logs/workspace.log)

| 门禁 | 执行命令与输出 | 退出 |
| --- | --- | --- |
| 祖先与 fixture | `git log -6`、`git merge-base --is-ancestor`、`git diff --exit-code`、`git diff --check`，另用 `sha256sum` 和 `jq` 核对历史值。 [祖先](logs/ancestry.log) · [fixture](logs/fixture.log) | 0 |
| Workspace 和示例 | `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check`，含 registry、fmt、Clippy 和 tests。另运行 `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate`。 [workspace](logs/workspace.log) · [示例](logs/example.log) | 0，0 |
| 候选 dev 三入口 | `cargo build --locked --workspace --bin mcbtodo --bin mcbtodo-daemon --bin mcbtodo-worker`。运行 `cargo xtask package --bin-dir target/debug --out-dir target/phase1-package`，再解包并记录 SHA-256。 [构建](logs/candidate-build.log) · [打包](logs/package.log) · [解包及哈希](logs/extract.log) | 0，0，0 |
| 固定二进制 smoke | `cargo xtask smoke --bin-dir target/phase1-package/extracted/usr/bin --sandbox`。 [sandbox](logs/fixed-sandbox.log) | 0 |
| 独立 Vault 旅程 | `cargo xtask smoke-vault-journey --bin-dir target/phase1-package/extracted/usr/bin`。 [旅程](logs/vault-journey.log) | 0 |
| 旧状态升级 | `git archive a429008d03c11e425aaf3b9b6039a5a93baa5244` 导出后用 `cargo build --locked --manifest-path target/phase1-baseline-src/Cargo.toml -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker` 构建。再跑 `cargo xtask smoke-workflow-history --bin-dir target/phase1-package/extracted/usr/bin --baseline-bin-dir target/phase1-baseline-src/target/debug`。 [导出](logs/baseline-export.log) · [构建](logs/baseline-build.log) · [升级](logs/historical-upgrade.log) | 0，0，0 |
| Reminder 恢复 | `uv run --offline --no-project evidence/runtime-application-phase1/reminder-crash.py target/phase1-package/extracted/usr/bin`。 [SIGKILL、重启和 SQLite](logs/reminder-crash.log) | 0 |
| 候选 release 三入口 | `cargo build --release --locked --workspace --bin mcbtodo --bin mcbtodo-daemon --bin mcbtodo-worker`。运行 `cargo xtask package --out-dir target/phase1-release`，解包并比对 service/LICENSE 并记录 SHA-256。最后运行 `cargo xtask smoke --bin-dir target/phase1-release/extracted/usr/bin --sandbox`。 [构建](logs/release-build.log) · [打包](logs/release-package.log) · [解包及哈希](logs/release-extract.log) · [sandbox](logs/release-sandbox.log) | 0，0，0，0 |
| 交叉编译检查 | `RUSTFLAGS="-D warnings" cargo check --locked --tests --target <target>`。与 CI portable job 同样选取 domain、ports、agent-codex、plugin、platform、protocol、execution、Worker、xtask。 [macOS ARM64](logs/aarch64-apple-darwin.log) · [Windows x86_64](logs/x86_64-pc-windows-msvc.log) · [Linux x86_64](logs/x86_64-unknown-linux-gnu.log) | 各 0 |

Linux AArch64 使用 Rust `1.100.0`、Bubblewrap `0.13.1`、Nushell `0.117.0`。dev 与 release 三入口均为原生 AArch64 ELF。交叉检查覆盖选定 crate 与测试目标的类型检查，原生三入口链接、运行及沙箱均待对应平台验收。构建使用本地 Cargo 缓存，运行用例使用临时 HOME 和测试夹具。主分支与远端追踪引用未移动，真实 Vault、生产服务和远端未参与验收。复跑时可给 `MCBTODO_PHASE1_LOG_DIR` 指定新证据目录以保留本次日志。[环境](logs/ancestry.log) · [release 产物](logs/release-extract.log)

## 未覆盖场景

- Phase 8 原生 macOS、Windows 及 Linux x86_64 运行，跨平台 sandbox、实际桌面通知、安装及 systemd 用户服务生命周期。Linux ARM64 的 TUI 证据来自自动 PTY 旅程，日常 Wayland/tmux 交互尚未实测。
- 真实 Codex 或第三方 Agent Provider、四槽进程在混合负载下的长时间运行、外部副作用的人工对账和通知系统的端到端幂等。Attempt fencing 覆盖持久化结果，业务外部系统的副作用需要各自的复核。
- 旧进程升级 fixture 只走一条获批的 Host 图。从旧 Worker/Agent 的在途状态升级、历史审批拒绝分支和其他版本数据库仍缺升级样本。Watcher 注册失败、永久失联及长时高频编辑缺少故障矩阵。Reminder 的真实进程 SIGKILL 用例命中第一次通知在途，最终尝试和 ACK 故障由 workspace 注入测试覆盖。

## Application 迁移依赖顺序

1. **固定现有用例和所有权。** 以本报告的历史 fixture、Inbox 旅程及现有用例矩阵作为门禁，按入口实际提供的等价业务场景比较结果、Revision 行为和持久化状态。先确定 Vault、Application、Runtime/Store 及各适配层的职责。
2. **统一 typed query 和选择上下文。** 在 Application 定义 owned DTO、查询和投影，同一有效快照提供目标种类、目标与相关对象 Revision 及预览。已有快照的调用方复用投影。CLI、MCP、Daemon 和 TUI 明确映射输入及呈现。
3. **完成一个 typed write 的纵向切片。** 用 Inbox 转 Task 固化 observed Revision、稳定 ID、回执、过期/锁冲突及未知结果，验证部分写入后的恢复。Application 持有 typed command 和业务验证，Vault 持有 Markdown、Revision、锁、原子发布能力和 Completion journal。
4. **按入口迁移同一用例。** 将 CLI、本地外部 Vault、默认 Vault 的 Daemon/TUI 接至已验证的 Application 命令和结果。接着迁移 MCP/client 的提议映射，复用目标验证和写命令，由提议队列负责 expected Revision、幂等键、审阅/应用意图与恢复。用备份和冲突回归约束适配层行为。
5. **让 Workflow Host action 复用稳定用例。** 延续已有的 Task 创建路径，逐个以历史 Revision 与 trace 检查运行时行为。Runtime/Store 继续持有调度、授权、Attempt fencing 和提交语义。Phase 1 的 Workflow DSL 与 IPC 保持原契约。 [Application 职责与覆盖矩阵](../../docs/architecture-assessment.md) · [架构工作流](../../.agents/workflows/architecture-evolution.md)
