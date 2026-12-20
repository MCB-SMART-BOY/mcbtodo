# Phase 6 事件重放与资源调度基线

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline)。当前复测见[工程手册](../../docs/engineering.md)。

Orca #45。2026-11-25 21:15（UTC+08:00）在 [Runtime 基线 `857c799`](https://github.com/MCB-SMART-BOY/mcbtodo/commit/857c7993e28795c1f5d449c624d68e070dcc7355) 上复测，**45 个测试通过，19 条 Cargo 命令及脚本退出码均为 `0`**。见[命令与退出码](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/exit-codes.tsv)和[归档日志](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs)。

## 路线图对照

业主路线图附件 `orca-paste-1795498204292-99290680-4515-497b-8e7d-07af1d9565c5.txt`，SHA-256 `84dfc6980b52b21d77a2caf24a71841cbd751e9ec8d99e71319ce0eb70a41752`。

| 节 | 本次基线 | 后续验收 |
| --- | --- | --- |
| §9（1101–1198 行） | 专用 `WorkUnitCompleted` journal、轮询、完成触发、独立定时调度 | Domain Event、journal/router、订阅、通用触发和可诊断事件环 |
| §14（1982 行起） | Scheduler/Supervisor、Worker 槽、attempt fence、Agent 局部预算、持久化 Approval | Resource Registry、类型化资源准入、lease 和实际预算强制执行 |
| §17（2357–2377 行） | Phase 6 在 Workflow 2.0 后实施。本目录锁定实施前的基线和回归输入 | 事件候选从 Phase 5 验收 SHA 起步。资源候选从事件路由验收候选起步，在同一资源候选 SHA 复跑继承门禁 |
| §18（2415–2490 行） | Case 1 的创建、安排、完成与历史切片，Case 3 的定时与审批切片，Case 4 的 Script、Agent 与人工审阅切片。验证部分历史 UUID、引用、执行证据与失败关闭语义 | 综合 E2E、通用 Wait 恢复、候选迁移前后的完整差分。§18 的规模、延迟和渲染指标未测 |

## 源码追踪

以下记录是固定 SHA 的源码边界。定向测试的具体观测见下一节。

| 路径 | 行为与边界 | 源码 |
| --- | --- | --- |
| WorkUnit 写入与恢复 | `complete_work_unit_with_evidence` 在 Vault 锁下核对 Markdown revision 和前置依赖。有效完成转换生成新的事件 UUID。已完成且无新证据是 no-op，补证据只更新 Markdown。创建、普通更新、直接编辑 Markdown 没有通用事件发布。完成先写 SQLite intent，原子发布 Markdown，再提交 journal。恢复按当前 Markdown SHA-256 区分旧版本（丢弃 intent）、新版本（提交原 UUID）及第三种版本（报冲突并保留编辑）。这是跨介质恢复协议。 | `crates/vault/src/persistence.rs`，入口和发布/恢复约在 1161、1781、1997 行 |
| Journal 与逻辑导入 | v1/v2 迁至 v3，历史来源允许为空，保留原事件及旧本地记录的投递资格。CLI 默认输出旧 JSONL，`--after` 为排他本地游标，分页最多 64。逻辑 `mcbtodo.completion-event/v1` 保留 UUID、observed revision、来源与证据，导入忽略来源 sequence，逐行应用，按 UUID 和内容防重，冲突报错。逻辑导入的记录可导出，完成触发跳过它们。 | `crates/vault/src/completion_journal.rs`、`apps/mcbtodo/src/vault_cli.rs`、`crates/application/src/completion_export.rs` |
| 注册、轮询与事件事务 | 注册时以 journal watermark 初始化 cutoff，重试同一规则 ID 保留原 cutoff。完成规则绑定 WorkUnit UUID 和已发布 workflow revision，要求 `missed=skip/overlap=queue`。后台轮询默认 Vault，以活跃规则最小持久 cursor 读取，忙或失败后退避重读。写事务重新查询活动规则，按 `(schedule_id,event_id)` 去重，receipt 的 `run_id` 唯一。run、receipt 与 cursor 同一 SQLite 事务提交，扫描未匹配记录也可推进 cursor。同一 UUID 可以命中不同规则并各得一次 run，这一点由源码约束推知。 | `apps/mcbtodo-daemon/src/runtime.rs` 约 414 行、`apps/mcbtodo-daemon/src/completion_poller.rs`、`crates/storage-sqlite/src/completion_store.rs` |
| 时间事务 | Interval/Cron 独立于事件 receipt，按 schedule 与 UTC occurrence 去重。调度事件批次生成的 runs 与 `next_at` 同事务更新。 | `crates/storage-sqlite/src/schedule_store.rs` |
| 调度与槽 | Scheduler 每 turn 最多准入一个推进项，以 `(due_ms,rowid)` 排序，使用 32 行页面及 sweep watermark。Host、Script、Agent 按保留的类别次序轮转，满槽时有独立的 Host 扫描。Supervisor 的 Starting/Active 共享配置范围 1–4 个 Worker 槽，退出后的结果 drain 最多 100ms，可延缓槽释放。Runtime 先 poll Supervisor 再准入。Approval 在 Host 上转为持久 `Waiting`，无 Worker claim。旧图没有通用 Workflow `Wait` 节点，槽位轮转只证明所列案例中的进展。 | `apps/mcbtodo-daemon/src/scheduler.rs`、`apps/mcbtodo-daemon/src/worker_supervisor.rs`、`apps/mcbtodo-daemon/src/runtime.rs` |
| Attempt 与结果 | 原子 claim 递增每个 run 的 epoch，约束单活 attempt。Ready 后先持久 `Started` 再发送 `Start`。结果按 attempt/run/revision/node/epoch/expected steps 绑定，Runtime 在提交前复核截止时间。可信结果的 step/trace/artifact、run 状态和预算结算同事务。重开时 running/cancelling 转 `OutcomeUnknown`，claimed/started attempt 失效，外部调用可能已经发生。固定 deadline 和 epoch 提供旧执行栅栏，可续约 lease 是后续门禁。 | `crates/storage-sqlite/src/run_store.rs` 约 401–505 行及恢复路径、`apps/mcbtodo-daemon/src/worker_supervisor.rs`、`apps/mcbtodo-daemon/src/runtime.rs` |
| 预算 | 旧 Agent 每个 run 最多 4 次、累计 60,000ms。claim 原子预留剩余时长，可信结算退还未用时间，未知或中断保留已预留量。输出字节走单独的结果策略。CPU、内存、网络、token 等资源的声明和实际限制仍需在候选中分别验收。 | `crates/storage-sqlite/src/agent_budget_store.rs`、`apps/mcbtodo-daemon/src/runtime.rs` |

## 实测断言

表中测试名省略了 Rust 模块前缀。每组标题链接原始日志，完整测试路径可在日志的 `test … ok` 行查看。该组 Cargo 命令和退出码可按同名 `id` 查阅。[命令与退出码](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/exit-codes.tsv)

### 事件与历史

| 日志 ID（退出码） | 测试 | 实测范围 |
| --- | --- | --- |
| [event-triggers](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/event-triggers.log)（0） | `cutoff_and_matching_survive_retry_and_offline_completion` | 注册前的完成及其他 WorkUnit 跳过，停机期间匹配完成在重启后生成一个 run，绑定规则和 revision、来源 UUID 正确，cursor 到 3，重启后 run 数仍为 1。重试旧注册保留 cutoff，晚注册跳过其 watermark 前历史。 |
| 同组 | `markdown_and_evidence_only_changes_do_not_queue_runs` | 直接写完成状态并补证据不记录事件，后续无关事件使 cursor 到 1，run 数 0。 |
| 同组 | `imported_completion_does_not_queue_a_run_or_hide_later_local_completions` | 导入历史保留原 UUID 和空来源，随后本地匹配完成使 cursor 到 2，唯一 run 来源是第二条。 |
| 同组 | `disable_during_page_read_keeps_queued_runs_and_blocks_new_deliveries` | 禁用后提交已读旧页只留下先前已排队 run，活跃 cursor 为 `None`。 |
| 同组 | `delivery_rolls_back_receipt_run_and_cursor_and_deduplicates_replayed_event` | SQLite 在 cursor 更新处 `RAISE(ABORT)`，cursor 留 0、无 run。Runtime 重开后投递原页，再以新 sequence 送同 UUID，cursor 到 2，只有一个 run。receipt 原子性由源码和故障后可成功重投共同佐证，测试未直接查询 receipt 行。 |
| 同组 | `unrelated_full_page_does_not_hide_a_later_matching_event` | 64 条无关完成后，第 65 条匹配，cursor 到 65，唯一 run 来自该事件。 |
| 同组 | `busy_journal_reader_backs_off_without_advancing_the_cursor` | Vault 写锁导致退避，cursor 0 且无 run，解锁后 cursor 1、一个 run。 |
| 同组 | `journal_read_failure_preserves_cursor_and_retries` | journal 路径暂换为目录，读失败期间 cursor 0 且无 run，恢复文件后 cursor 1、一个 run。 |
| 同组 | `injected_completion_store_uses_the_registered_cutoff` | 注入 journal watermark 41，读后到 42，一个 run 绑定给定事件和规则，Vault journal 为空。 |
| 同组 | `busy_registration_can_retry_without_a_partial_rule` | 持 Vault 锁时返回 `Conflict` 且无部分规则，解锁后同 ID 注册成功。 |
| [event-poll-retry](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/event-poll-retry.log)（0） | `delivery_failure_retries_from_the_durable_cursor` | 注入消费 Store 投递失败，退避后以持久 cursor 重读原页，随后推进。 |
| [vault-page](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/vault-page.log)（0） | `completion_page_reconciles_a_pending_publication` | 读页处理已发布但未提交的 intent，返回原事件。 |
| 同组 | `completion_pages_are_bounded_and_resume_after_an_exclusive_cursor` | 64 条上限，下一页从排他 cursor 续读，末页之后为空。 |
| [vault-reconcile](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/vault-reconcile.log)（0） | `recovery_discards_intent_before_markdown_publication` | Markdown 仍为旧版本时清掉 intent。 |
| 同组 | `recovery_commits_the_original_event_after_markdown_publication` | Markdown 已发布时提交原 UUID。 |
| 同组 | `recovery_retains_an_ambiguous_event_and_preserves_the_human_edit` | 摘要出现第三种版本时保留人工编辑与 pending intent 并报冲突。 |
| [vault-hot-journal](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/vault-hot-journal.log)（0） | `completion_snapshot_recovers_a_hot_journal_on_a_disposable_copy` | 合成已刷盘的未提交 SQLite DB/rollback 文件对，在一次性副本上恢复并验证暂存完成。 |
| [vault-v1](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/vault-v1.log)（0） | `version_one_pending_completion_migrates_without_assigning_an_origin` | v1 pending 升 v3，保留事件内容、sequence 1、observed revision 及本地投递资格，不补来源。 |
| [vault-v2](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/vault-v2.log)（0） | `version_two_journal_retains_origin_and_workflow_delivery` | v2 pending 保留来源与 workflow 投递。 |
| [cli-export](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/cli-export.log)（0） | `vault_commands_create_and_schedule_work_with_dependency_checks` | 创建项目/Task/WorkUnit、错误时区偏移拒绝且文件未变、按依赖完成。合计仅两条合法完成事件，覆盖普通 JSONL、分页与逻辑 envelope、UUID/设备 ID/observed revision 和非法 cursor。 |
| [cli-import](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/cli-import.log)（0） | `logical_completion_import_retries_a_partial_file_and_preserves_identity` | 第二行坏 key 不撤销第一行。来源 sequence 456 导入为本地 1，原 envelope 和 Markdown 字节保留。重送只计 already recorded，老 UUID 改 `created_at` 报冲突，历史保持原样。 |

### 调度、审批与执行恢复

| 日志 ID（退出码） | 测试 | 实测范围 |
| --- | --- | --- |
| [scheduler](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/scheduler.log)（0） | `full_slot_admits_only_host_across_pages_and_poll_release_admits_one_worker` | 单槽从 Starting 进 Active，两页前置 Worker 等候项不阻塞 Approval 到 `Waiting`。等候 Agent/Script 无 claim 或扣费。释放后有序推进，Agent 仅 claim 一次。重开保留审批和账本。 |
| 同组 | `script_and_agent_keep_their_turn_across_host_backlog_and_saturated_turns` | 76 个老 Host 项，新老 Host 持续进入，交替满槽时 Script、Agent 各保有轮次。 |
| 同组 | `injected_clock_drives_due_boundary_and_recovery_keeps_clock_occurrence_unique` | due 前 1ms 无 run，`RunOnce` 在越过两个周期后只产生一次补跑和当期 run。重开 ID 不变，两条均等待审批、无 step。 |
| [sqlite-clock-rollback](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/sqlite-clock-rollback.log)（0） | `clock_delivery_rolls_back_a_partial_batch_and_retries_after_restart` | 第二个 occurrence 写入失败使批次 rollback，0 run、排程未变。重开重投恰好 3 个 occurrence，`missed_occurrences=2`，`next_at` 为下一周期。 |
| [approval](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/approval.log)（0） | `approval_survives_restart_and_rejection_produces_a_report` | 重开保持 Waiting，拒绝错节点与重复决定。有效拒绝路径完成且有 8 字节报告 `Declined`，另一分支跳过。 |
| [stuck-worker](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/stuck-worker.log)（0） | `script_worker_that_ignores_cancel_loses_its_execution_slot_without_replay` | 本地假 Worker 忽略取消仍被回收，查 `/proc` 确认进程清除。审批在占槽期间成功进入 Waiting，Worker run 变 Unknown 且重开不重跑。 |
| [deadline-fence](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/deadline-fence.log)（0） | `expired_script_result_is_fenced_at_commit` | 在提交处给过期 Script 成功结果，转 Unknown，无 step 历史。 |
| [result-rollback](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/result-rollback.log)（0） | `result_commit_failure_becomes_unknown_without_replay_after_restart` | SQLite 拒写 step 后 run Unknown、attempt invalidated、无历史，重开不再起 Worker。 |
| [sqlite-full-binding](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/sqlite-full-binding.log)（0） | `worker_attempts_are_started_once_and_fenced_by_their_full_binding` | Start、结果提交不可重复，错误绑定及旧 attempt 不提交，单个有效结果持久化。 |
| [sqlite-restart-epoch](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/sqlite-restart-epoch.log)（0） | `worker_attempt_epochs_increase_and_restart_invalidates_uncertain_work` | 后续节点 claim epoch 递增，重开使未决 attempt 失效并拒绝迟到结果。 |

### Agent 预算与容量

以下 14 项的 Cargo 命令退出 `0`。测试使用临时目录下的本地假 Agent adapter。 [agent-budget.log](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/logs/agent-budget.log)

| 测试 | 实测范围 |
| --- | --- |
| `occupied_worker_keeps_the_next_agent_pending_without_claiming_budget` | 单槽占用时第二个 run 保持 Pending，0 attempt、0 扣费、0 呼叫。第一个断连后转 Unknown，第二个取得槽并完成，账本调用数 1。 |
| `two_worker_slots_bound_claims_and_isolate_cancellation` | 两槽同时运行，第三个 Pending 且账本为 0。取消第一项释放一槽，第三项完成，第二项仍独立运行并完成。 |
| `restart_fences_both_started_workers_and_preserves_pending_work` | 两个已开始的连接在 Runtime drop 后关闭。重开后两项 Unknown、0 step、各保留 1 次费用，第三项仍可取得槽并完成。 |
| `agent_disconnect_after_receiving_request_is_uncertain_and_not_replayed` | 接到请求后断连，run Unknown、0 step、账本 `(1,60000)`，重开无重投。 |
| `malformed_agent_reply_keeps_provider_identity_without_payload` | 无效响应只留下 provider 诊断，run Unknown、无 step、全额保留预留，重开无重投。 |
| `agent_reply_with_undeclared_output_is_uncertain_and_not_replayed` | 返回未声明字段时转 Unknown，无 step，预留保留且重开无重投。 |
| `agent_output_budget_accepts_exact_bytes_and_fences_overflow` | UTF-8 输出 JSON 恰好达上限可接受并继续至审批，低一字节则沿 Unknown 路径隔离。 |
| `agent_budget_call_cap_is_shared_across_nodes_and_survives_restart` | 审批前两次调用，重开批准后再两次。第五次因耗尽失败，假 adapter 未接到第五次请求，另一个 run 可独立扣费。 |
| `agent_budget_deadline_cancels_worker_without_replaying_uncertain_call` | 预填已消费 57,000ms，剩余 3,000ms 的调用到期断开，转 Unknown，账本 `(2,60000)`。 |
| `agent_budget_interrupted_claim_is_never_refunded_or_replayed` | 已消费 25ms 后 claim 剩余窗，重开转 Unknown，账本 `(2,60000)`，无 adapter 呼叫。 |
| `agent_attempt_claim_failure_rolls_back_the_budget_and_run_state` | SQLite 拒绝插 attempt，保留 Pending、账本 `(0,0)`、无 Worker/呼叫。去掉故障并重开后正常 claim 一次。 |
| `agent_budget_rejects_a_stale_claim_without_charging_or_dispatching` | 以旧 step count claim 被拒，账本保持 `(1,25)`、无 Worker/呼叫。 |
| `agent_budget_authorization_denial_is_an_attempt_without_adapter_contact` | 授权拒绝记一次 attempt 和失败 trace，耗时小于总窗，无 adapter 呼叫。 |
| `agent_budget_fails_closed_on_unaccounted_agent_history` | 删除已有调用的预算表后重开，历史无法核算时 fail closed，无 adapter 呼叫。 |

## 复跑与范围

两轮均使用 Linux AArch64、rustc 1.100.0 和 Cargo 1.100.0，设置 `CARGO_BUILD_JOBS=2` 和 `CARGO_PROFILE_TEST_DEBUG=0`。21:15 的复测另设 `CARGO_PROFILE_DEV_DEBUG=0`，并先构建 Worker。

[当时的脚本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-baseline.sh)仅在受测提交 `857c799` 且已跟踪文件无改动时运行。脚本使用离线依赖缓存、合成样例、临时 Vault 和临时用户目录，逐组检查退出码与测试数量。当前版本的验证入口见[工程手册](../../docs/engineering.md)。

| 轮次 | 脚本退出码 | 记录 |
| --- | --- | --- |
| 2026-11-25 21:13（UTC+08:00） | 127 | 初版漏构建 `mcbtodo-worker`。Agent 组退出 101，3 通过、11 失败，日志含 Worker 缺失、连接等待失败和一处耗时断言。运行中的 Bash 在脚本同时补行时读到了截断命令并结束。保留已完成命令和终端退出记录。 [退出码](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211309-c7U98E/exit-codes.tsv) · [原始 Agent 日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211309-c7U98E/logs/agent-budget.log) · [脚本退出记录](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211309-c7U98E/script-exit.txt) |
| 2026-11-25 21:15（UTC+08:00） | 0 | 增加定向 Worker 构建并在保存脚本后运行，Agent 组 14/14，19 条命令合计 45 项全过。 [退出码](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/exit-codes.tsv) · [脚本退出记录](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase6-event-resource-baseline/run-20261125T211538-26g55M/script-exit.txt) |

旧完成触发的实测覆盖 SQLite `ABORT` 后重开、已提交状态重开及不同本地 sequence 重送。独立进程强杀、提交后未 ack、持久业务效果去重和跨介质恢复在候选中各自设验收点。历史数据保留与旧 fail-closed 语义可按实测表复查。通用事件、订阅、事件环、可续约 lease、通用 Wait、跨资源公平性和统一预算由下游候选验证。 [下游验收样本](ACCEPTANCE.md)
