# #41 Workflow Application 验收

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application)。当前复测见[工程手册](../../docs/engineering.md)。

2026 年 11 月 25 日在原生 Linux AArch64 上验收代码提交
`b612c6ad9e6980481889d3b6d3ab0dcfc078d5da`。Workspace 共通过 746 项测试，
失败和忽略均为 0。固定二进制通过 sandbox、旧状态升级、Inbox Vault 旅程和
CLI 核对与授权撤销。测试使用 Rust `1.100.0`、Bubblewrap `0.13.1`、
Nushell `0.117.0` 和 tmux `3.8`。TUI 走自动 PTY，用例中的 Agent 服务由夹具提供。
[平台](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/platform.log) · [退出码](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/exit-codes.tsv)

## 固定提交和职责

| 提交 | 验收用途 |
| --- | --- |
| `857c7993e28795c1f5d449c624d68e070dcc7355` | Runtime 联合验收起点。使用该提交的 Phase 1 原生 dev 包解出的 CLI、Daemon、Worker 创建旧运行状态。 |
| `412b7643063b56e1c607b4f983a74181daafdca5` | Application 定义工作流命令、结果和类型化错误，Daemon 用 `workflow_ipc` 保留旧的请求、响应和错误类别。 |
| `b612c6ad9e6980481889d3b6d3ab0dcfc078d5da` | Application 接收固定 Revision 和步骤历史，推进 Host 节点并决定 Worker 领取及结果写入。 |

`WorkflowRunCommands` 管理运行、取消、审批、核对、历史查询、脚本授权和排程
注册。它注入 `WorkflowRepository`、`RevisionStore`、完成日志仓储和墙钟。
`PreparedRun` 和 `WorkflowExecution` 用发布 Revision 和已记录步骤求值。Daemon
调度器负责队列轮转、容量及到期唤醒，Worker 监督器负责进程、单调时钟、帧身份、
Start 释放、取消及回收。SQLite 事务保留运行 ID、Revision、审批令牌依赖的步骤
顺序、调度游标、预算与 Attempt 绑定的持久化规则。
[命令](../../crates/application/src/workflow_runtime.rs) ·
[执行](../../crates/application/src/workflow_execution.rs) ·
[IPC](../../apps/mcbtodo-daemon/src/workflow_ipc.rs) ·
[业务存储端口](../../crates/ports/src/workflow.rs)

## 入口覆盖

| 入口 | 已有操作和实测行为 |
| --- | --- |
| 共享 Application 与旧 IPC | `workflow_command_contract_is_shared_by_application_and_legacy_ipc` 在两个独立临时 RunStore 中执行同一场景。它核对运行 ID 幂等、缺失运行、缺失和过期审批令牌、正确令牌通过、步骤查询、取消与重复取消、已启动尝试进入取消中、未知结果一次性核对及 Interval 注册。旧 IPC 路径对请求及响应进行帧往返。 [测试](../../apps/mcbtodo-daemon/src/runtime_tests.rs) · [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/contract.log) |
| CLI 运行、查看与审批 | `workflow run`、`inspect`、`runs`、`trace`、`artifact`、`approve`、`reject`、`cancel` 经过真实 CLI 与 Daemon。历史升级用旧令牌继续等待态，sandbox 跑拒绝分支并读取其工件，Worker 取消用例检查最终状态。命令测试同时验证缺少 `--review` 时 CLI 在连接前拒绝审批。 [历史升级](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/historical.log) · [sandbox](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/sandbox.log) · [workspace](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/workspace.log) |
| CLI 核对、授权与调度 | `workflow resolve` 在脚本写入隔离输出后中断临时 Daemon，并在重启后记录人工观察。第二次核对返回 Conflict，原运行保持 `outcome_unknown` 且步骤仍为 0。`authorize-script` 保有 Revision 与节点绑定，`revoke-script` 撤销后再入队被授权检查拒绝。`workflow schedule` 在 sandbox 中验证 Cron、Interval、Dependency、WorkUnit Completion、inspect 和 disable，覆盖重启及重复事件。 [恢复](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/cli-recovery.log) · [sandbox](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/sandbox.log) |
| TUI Workflow | Workflow 视图提供分页列表、详情、步骤轨迹和审批确认。单测核对当前显示的 run、节点和令牌，验证异步列表、详情和确认。sandbox 通过 PTY 驱动批准及拒绝，对照随后在 CLI 看到的终态和 Vault 写入。 [TUI 测试](../../crates/tui/src/tui/workflow_tests.rs) · [workspace](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/workspace.log) · [sandbox](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/sandbox.log) |
| MCP Workflow | `mcp serve` 的 `propose_workflow_draft` 保留精确图与源码快照，重复提交返回同一提案 ID 和 Revision。提交保留待人工审查状态，TUI 批准只发布 Revision。sandbox 通过独立 CLI 入队并确认脚本仍需单独授权。 [MCP 测试](../../apps/mcbtodo/src/mcp/tests.rs) · [sandbox](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/sandbox.log) |
| Proposal 回归 | CLI `proposal list/show/apply/reject` 和 TUI 提案审阅共用 Client 队列。独立 Vault 旅程覆盖 CLI 捕获、MCP 幂等提交、TUI 批准、过期 Inbox Revision 拒绝以及备份恢复。 [Vault 旅程](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/vault.log) · [断言](../../xtask/src/smoke/vault_journey.rs) |

历史升级用旧 CLI 和 Daemon 创建等待态及持久化历史，然后在同一临时 HOME
替换成候选进程。除审批令牌外，还比较固定 Revision
`8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9`、
六个步骤的顺序和结果、工件字节、WorkUnit Evidence、Completion Event
序列及备份恢复后的运行与提案。删除原始源码后继续使用发布快照。
[历史用例](../../xtask/src/smoke/workflow_history.rs) · [升级日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/historical.log)

`worker_attempts_are_started_once_and_fenced_by_their_full_binding`
拒绝重复领取、Start 前结果、错误节点 Start、错误 epoch 和重复结果。
`worker_attempt_epochs_increase_and_restart_invalidates_uncertain_work`
验证 epoch 递增，重启拒绝旧 Worker 写入，已提交步数保留。
`failed_worker_result_transaction_keeps_attempt_started_and_run_unchanged`
验证事务失败时保留 Started 和运行状态。sandbox 还复测已启动 Worker 中断和
取消。临时脚本写入后中断的进程级核对保留 `outcome_unknown`，人工回执独立记录。
[SQLite 断言](../../crates/storage-sqlite/src/run_store.rs) ·
[Attempt 日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/fencing.log) · [CLI 核对日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/cli-recovery.log)

## 复跑和退出码

保留候选代码提交的独立工作区，将本目录的两个脚本放入该工作区的
`evidence/workflow-application/`。从同级 `runtime-joint-acceptance` 工作区
提供 `857c7993` 的已解包 dev 二进制，或将参数指向同一候选的对应解包目录。
联合验收的 `mcbtodo-linux-aarch64.tar.gz` 的 SHA-256 为
`bbfa5f49012b9c1921b0f3a5f731c28a966f2c649bbd5e3e9d41dddf5d1a2d7a`。
二进制日志记录三份旧可执行文件和三份候选可执行文件的实际 SHA-256 及 ELF 架构。
[脚本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/run-checks.sh) · [二进制](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/binaries.log)

```sh
bash evidence/workflow-application/run-checks.sh \
  ../runtime-joint-acceptance/target/phase1-package/extracted/usr/bin
```

| 命令 | 退出 |
| --- | ---: |
| `cargo build --locked --workspace` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/build.log) | 0 |
| `cargo test --locked -p mcbtodo-daemon workflow_command_contract_is_shared_by_application_and_legacy_ipc` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/contract.log) | 0 |
| `cargo test --locked --workspace worker_attempt` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/fencing.log) | 0 |
| `MCBTODO_REQUIRE_SANDBOX=1 cargo xtask check` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/workspace.log) | 0 |
| `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/example.log) | 0 |
| `cargo xtask smoke --bin-dir "$bin_dir" --sandbox` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/sandbox.log) | 0 |
| `cargo xtask smoke-workflow-history --bin-dir "$bin_dir" --baseline-bin-dir "$baseline_bin_dir"` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/historical.log) | 0 |
| `cargo xtask smoke-vault-journey --bin-dir "$bin_dir"` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/vault.log) | 0 |
| `bash evidence/workflow-application/cli-recovery.sh "$bin_dir"` [日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/cli-recovery.log) | 0 |

第一次开发烟测在含 Proposal 草稿的提交上把二进制放进 `/tmp`，stdio
探针因可写祖先路径被拒绝，退出 1。固定候选在工作树的 `target/` 中
保存二进制，并通过完整 sandbox smoke。补充 CLI 检查最初缺少临时状态目录，
随后因目录权限被拒绝，两次退出 1。改用 CLI `init` 建立私有工作区后，
一次完整复跑未捕捉到临时沙箱输出，CLI 探针退出 1。改用 sandbox smoke
已有的 Bash 停驻夹具，确保观察到输出再中断 Daemon，完整复跑通过。
[早期 smoke](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/sandbox-initial.log) ·
[CLI 初始化](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/cli-recovery-initial.log) ·
[CLI 权限](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/cli-recovery-permissions.log) ·
[输出观察](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/cli-recovery-marker.log)

测试脚本清除桌面会话变量。可写用例使用临时 HOME、fixture 及本地子进程。
主分支和远端追踪引用均保持 `a429008d03c11e425aaf3b9b6039a5a93baa5244`。
真实 Vault、生产服务及远端隔离于本次运行。平台证据限 Linux AArch64，
实际 systemd 用户服务、桌面通知与其他平台原生运行仍需各自验收。
[平台与引用](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/platform.log)

## 后续 Proposal 迁移接入点

`task_347032128876` 从固定 Workflow 提交接续。Client 的 `proposal::submit`
和 `Queue::{review,reject,apply}` 提供现有决策入口，`lock_queue`、`read`、
`persist` 和备份快照接口提供文件端口提取位置。Vault 继续持有 Markdown 写锁，
Application 继续提供精确 Workflow Revision 发布。后继应复跑 Client 测试中的
过期 Inbox 审查、`applying_workflow_proposal_can_retry_after_publication_before_receipt`
及 `interruption_after_a_vault_write_fences_retries`，并复用独立 Vault 旅程。
[Client 实现](../../crates/client/src/proposal.rs) · [workspace](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/workspace.log) ·
[Vault 旅程](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/workflow-application/logs/vault.log)
