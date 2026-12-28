# 架构验收记录

<a name="architecture-acceptance-assessment"></a>

**2026-12-18，mcbtodo 0.2.3** · 验收对象为 [`v0.2.3`](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.2.3) 的 `7f54327` 和本次发行构建。这里区分自动化通过的场景、人工操作记录和仍未验证的能力。[当前架构](architecture.md)解释组件职责，[项目蓝图](blueprint-review.md)讨论产品覆盖。

[根 Scope 标准](vault-standard.md)与[工程架构](vault-architecture.md)已批准。[单根业务验证](workspace-commit.md)、[常驻服务验收](workspace-resident.md)与[历史存储实验](vault-authority.md)分别记录。下列旧库验收未覆盖新库、迁移或多设备写入权切换。

## 开发版增补 · 2026-12-18

Linux 上用独立 HOME 从已发布 0.2.3 生成旧备份，并在原路径换用开发版重新备份。分别验证空库、显式库身份和无身份库，换路径后检查日计划、撤回、外部编辑冲突、依赖重新解锁、偏好、工作流和设备授权。强制终止正在写入暂存副本的备份进程及恢复进程，均未发布半份目标，同路径重试成功。强制终止并重启 Daemon 后仍暂停自动化。另见[导入与校验测试](../apps/mcbtodo/src/backup_tests.rs)和[计划发布与恢复测试](../crates/vault/src/persistence/plan/publication/tests.rs)。本次为同机进程级演练，跨硬件迁移和断电耐久性尚无实测结论。

## 0.2.3 验证了什么

| 场景 | 结果与验证入口 | 范围 |
| --- | --- | --- |
| 工作区与打包 | 本地工作区测试 1,216 通过、0 失败、16 忽略。[标签 CI](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50311712236)和[发布准备](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50311712570)均通过 | Linux 两种架构构建并运行解包冒烟测试。macOS、Windows 覆盖范围见[平台矩阵](architecture.md#平台验证范围) |
| 真实终端刷新 | 33,465 份合成 Markdown 的内容摘要在测试后保持一致。460 次伪终端操作通过，含 60 次预热，正式样本 400 次 | 通过[测试程序](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/xtask/src/smoke/latency.rs)观察组合视图请求和实际屏幕变化。样本来自本机夹具，不能推算每台设备的延迟 |
| 桌面工作台 | [独立 GUI](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.2.3/gui/Cargo.toml)的 13 项测试及 Clippy 通过。另用 [Xvfb](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/gui/smoke-x11.sh) 实跑空库编辑至解锁、跨日整理与共享计划三组窗口操作，见[桌面实录](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.2.3/docs/gui-daily.md#arrange-the-day-with-another-person-or-an-agent) | 这批测试不能覆盖字体、输入法、窗口管理器或真人长时间操作 |
| 增量与并发 | 另以 release 构建运行 5 项 Vault 实验和 9 项应用实验，通过了恢复、捕获、并行分区与批次负载检查 | [测量入口](vault-stages.md)给出复测命令。历史性能数字保留原版本和测量口径 |
| 安装、升级、重启 | 本地 AUR 构建的工作区冒烟测试通过。从 0.2.1 升至 0.2.3，换用 AUR 构建重启后撤回操作成功，已观察到前置工作恢复可执行，后继重新阻塞 | 限本次受控工作区及版本组合。升级其他旧库前仍需备份与演练 |

以上本地计数来自同日发行验证日志。各组有交叉，不能相加为不同测试总数。[持续集成配置](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/.github/workflows/ci.yml)和[发布准备配置](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/.github/workflows/release-preparation.yml)记录自动运行的检查。下面的命令在仓库根目录复测当前检出版本。

```sh
cargo xtask verify
cargo xtask smoke daily
```

## 改动后怎样验收

| 变更 | 最小验收场景 | 出错时重点核对 |
| --- | --- | --- |
| 依赖或完成 | [同一批完成前置和后继](../apps/mcbtodo-daemon/src/server/ipc/tests.rs)，重读事件和新就绪集合 | 事件是否恰好一次、顺序是否有效、已完成项是否被误报为解锁 |
| 计划与撤回 | [计划回归](../apps/mcbtodo/tests/plan.rs)与[跨日操作](resume.md) | 外部写入是否让旧预览过期，重启是否仍以已提交文件为准 |
| 监听和解析 | [同 mtime 覆盖、遗漏事件、缓存恢复](../crates/vault/tests/session.rs) | 强制完整读取后结果是否相同，旧观察是否仍然不可变 |
| 锁与多文件发布 | [发布故障](../crates/vault/src/persistence/plan/publication/tests.rs)与[读取边界](../crates/vault/src/projection.rs) | 子进程继承描述符后原读取应及时释放锁，其他活动读者仍能阻止冲突写入 |
| 多消费者 | [并发与投影失败](../crates/application/tests/concurrent_views.rs)及[真实本地连接](../apps/mcbtodo-daemon/src/server_tests.rs) | 客户端不能安装半份响应，刷新失败不得让已提交写入执行第二次 |
| Workflow Agent | [授权、预算、取消与重启](../apps/mcbtodo-daemon/src/agent_budget_tests.rs) | 结果未知时旧尝试应失去提交资格，已派发操作不得自动重放 |

## 验证边界

WorkItem 原生编辑、旧 Task/WorkUnit 运行路径和离线演练都有测试。三者支持的文档和动作不同。全库演练成功后，仍要在[正式迁移](storage-and-sync.md#explicit-workitem-migration)中重新检查所选对象。文件系统监听有明确的[适用条件](vault-capture.md)。干净系统安装、长期运行可靠性和打包 Worker 的组合故障仍待完整验收。上述结果不覆盖跨机同时提交、设备授权、断电下任意存储设备的行为或长期无人值守运行。

## 历史证据

下列链接按原始主题定位，包含当时的目标、未落地建议与局限。旧记录中的“当前”“下一步”均以该记录日期为准。

<a name="end-to-end-evidence"></a>

### 端到端演练

[早期端到端记录](archive/architecture-assessment.md#end-to-end-evidence)保留工作流、审批、备份与沙箱的演练条件。当前入口见[冒烟程序](../xtask/src/smoke.rs)。

<a name="representative-adapter-coverage"></a>

### 适配器覆盖范围

[适配器覆盖与审批边界](archive/architecture-assessment.md#representative-adapter-coverage)记录共享规则和各客户端接入情况，可对照[工作流适配器](agent-adapter.md)。

<a name="milestones"></a>

### 各阶段的验收记录

[分阶段验收矩阵](archive/architecture-assessment.md#milestones)与[完整评估](archive/architecture-assessment.md)保留原有路线图、审计、演进建议和各阶段的证据。

<a name="native-ci-verification-follow-up-2026-11-23"></a>

### 原生平台验证（2026-11-23）

[当时的原生平台验证](archive/architecture-assessment.md#native-ci-verification-follow-up-2026-11-23)用于回查早期环境差异。本版平台范围见本文首表。

<a name="planning-one-day-together-2026-12-18"></a><a name="resuming-work-and-delegating-daily-actions-2026-12-18"></a><a name="editing-from-an-empty-workspace-2026-12-18"></a><a name="batch-writes-and-the-daily-workspace-2026-12-18"></a>
<a name="completion-and-batch-reads-2026-12-18"></a><a name="parse-recovery-and-daily-queries-2026-12-18"></a><a name="local-change-capture-2026-12-18"></a><a name="daemon-submission-and-observation-2026-12-18"></a>
<a name="meros-facade-and-execution-2026-12-18"></a><a name="planning-batches-and-structural-projections-2026-12-18"></a><a name="phase-4-scheduling-product-slice-2026-11-30"></a><a name="phase-8-offline-workitem-exchange-2026-11-30"></a>
<a name="18-case-2-research-project-baseline-2026-11-29"></a><a name="linux-installation-lifecycle-preflight-2026-11-30"></a><a name="phase-2-joint-acceptance-2026-11-28"></a><a name="native-workitem-performance-fixture-2026-11-25"></a>
<a name="workspace-source-audit-2026-11-23"></a><a name="read-only-projection-snapshot-contract-and-exporter-2026-12-15"></a><a name="meros-stage-3-adapter-evaluation-2026-12-15"></a><a name="meros-stage-3b-1-adapter-closure-2026-12-15"></a>
<a name="meros-production-workunit-graph-integration-m1m2-2026-12-17"></a><a name="explicit-workitem-migration-2026-11-27"></a><a name="native-workitem-dependency-editing-2026-11-25"></a><a name="workitem-migration-preview-2026-11-25"></a>
<a name="graph-dependency-commands-2026-11-23"></a><a name="background-outline-reads-2026-11-23"></a><a name="deadline-command-dispatch-2026-11-23"></a><a name="shared-outline-client-2026-11-23"></a>
<a name="terminal-client-extraction-2026-11-23"></a><a name="runtime-and-data-ownership"></a><a name="defensive-code-review-2026-11-22"></a><a name="resource-scheduling-review-2026-11-22"></a>
<a name="bounded-worker-concurrency-follow-up-2026-11-23"></a><a name="runtime-phase-1-scheduler-extraction-2026-11-25"></a><a name="runtime-phase-1-workspaceservice-extraction-2026-11-25"></a><a name="workflow-application-migration-2026-11-25"></a>
<a name="release-preparation-refresh-2026-11-23"></a><a name="background-service-and-terminal-client-2026-11-23"></a><a name="recursive-workitem-capture-2026-11-25"></a><a name="shared-calendar-query-over-local-ipc"></a>
<a name="shared-outline-query-over-local-ipc"></a><a name="shared-inbox-query-and-triage-over-local-ipc"></a><a name="shared-graph-browsing-over-local-ipc"></a><a name="latest-review"></a>
<a name="documentation-and-workflow-verification"></a><a name="platform-and-publication-boundary"></a><a name="cross-cutting-architecture-finding"></a><a name="target-boundary"></a>
<a name="evidence-limits"></a><a name="stdio-agent-plugin-slice-2026-11-23"></a><a name="shared-creation-timer-and-workflow-commands-2026-11-23"></a><a name="typed-workflow-client-boundary-2026-11-23"></a>
<a name="proposal-application-2026-11-27"></a><a name="proposal-commands-2026-11-24"></a><a name="historical-workflow-revision-2026-11-24"></a><a name="vault-coverage-and-graph-updates-2026-12-17"></a>
<a name="shared-vault-views-2026-12-17"></a><a name="workitem-field-reads-2026-11-25"></a><a name="phase-0-inbox-vault-journey-2026-11-24"></a><a name="shared-workitem-query-slice-2026-11-27"></a>
<a name="persistent-saved-views-2026-11-27"></a><a name="workitem-editing-and-text-search-2026-11-27"></a><a name="versioned-action-registry-in-application-2026-11-27"></a><a name="recoverable-task-creation-november-27-2026"></a>
<a name="workitem-batch-operations-structural-moves-and-recovery-2026-11-28"></a><a name="phase-3-proposal-command-registry-2026-11-28"></a><a name="phase-3-modal-keymap-and-command-hints-2026-11-29"></a><a name="native-workitem-completion-history-2026-11-28"></a>
<a name="phase-3-joint-tui-workspace-2026-11-30"></a><a name="workflow-v2-typed-system-and-workquery1-read-adapter-2026-11-29"></a><a name="phase-5-workflow-node-acceptance-baseline-2026-11-29"></a><a name="case-4-offline-research-workflow-2026-11-29"></a>

[按原章节标题查阅历史全文](archive/architecture-assessment.md) · [工程历史目录](archive/README.md)
