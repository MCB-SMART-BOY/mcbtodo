> 项目来源记录。私有包 `originals/mcbtodo-phase0-8-acceptance.md` 的原始 SHA-256 为 `eea3a4a3cf4caef1b96885351a8ad3cf5d37aab364ee38e15c5225e5e352237d`。公开版省略个人路径、主机标识和 URL 跟踪参数。

# mcbtodo Phase 0–8 验收索引

对应路线图 §17、§18 和 Runtime & Application 架构审查。最终验收使用一个干净的联合提交。每条结果记录完整 SHA、平台、入口、fixture、命令、退出码、预期与实测、证据附件。独立候选和基线数据用于复跑对照。

## 已交付候选的接入检查

| 接入任务 | 需要纳入的证据和验证 |
| --- | --- |
| WorkItem 迁移预览 `task_8e23fd9791e7` | 从事项 34 的验收 SHA 起步，复用事项 31 的 `0d5c8abb7f799d020a4130c0a67f9cb470add1cc` 混合 Vault 和独立冲突样本。补齐事项 29 新增的估时与计划字段，逐项比对 CLI/MCP 语义、迁移预览、原文件树哈希。检查点包括目标路径冲突、不能无损映射、Workflow Binding、Evidence、事件与 revision。 |
| Phase 1 汇总 `task_131ed914cf03` | 以迁移预览为主线，核对事项 32 的 `b4f9149eedcffdee6fa51165165f46abbb696b11` 及其历史 Workflow、提案和 Inbox 修复是否已进入候选。保留首次 smoke 的失败日志和候选上连续两次默认 Vault smoke 的结果。 |
| Runtime 联合验收 `task_efc53773b92b` | 从事项 37 的验收 SHA 起步，核对事项 24、30、37 的代码和用例均已进入候选。在同一 SHA 跑握手、取消、超时、退出 drain、重启、stale fencing、Host 在满 Worker 槽时推进、完成事件去重和快照失效。 |
| Phase 3 大 Vault `task_72d5997d47fa` | 核对事项 25 的 `fddc284ca4bd27ed26ec2e7ce8503b59d70b64aa` 或等价修复已进入候选，尤其是 Calendar 分帧、单快照顺序、版本互通。用事项 15/25 的原 fixture 在真实 Daemon/PTY 复跑 2022-06 的 508 行与 2020-01 的 336 行。随后在联合候选的 10,000+ WorkItem fixture 采集 Day/Week/Month 及慢查询期间的输入和渲染样本。 |
| Action Registry `task_a6e1e0863712` | 核对事项 36 的候选与 Application/ProposalService 接缝。需附两种新增 Action 的真实执行轨迹、已发布版本/Schema/实现身份绑定测试，以及遍历核心不随新增动作变化的提交差异。 |

## 同一联合提交的验收范围

| 范围 | 可验证证据 |
| --- | --- |
| Phase 0 | 基线 `a429008d03c11e425aaf3b9b6039a5a93baa5244` 的 Markdown schema、CLI/MCP/Daemon 协议、Vault fixture、回归和性能记录可复跑。恢复备份后核对原文件与已发布 revision 字节，历史 Workflow 在候选上回放并核对状态、步骤与证据。 |
| Phase 1 | 从正常入口创建独立项和多层树，执行合法转换和非法路径。验证 v1 Task/WorkUnit 与 v2 WorkItem 的 UUID、引用、父子关系、依赖、估时、计划、Binding、Evidence。显式迁移前后比对，覆盖冲突、环、旧数据保留和备份恢复。 |
| Phase 2 | 在 CLI/TUI 上查询同一 Vault，核对 Filter/Sort/Group、持久化 Saved Views、今日/逾期/Next/Waiting/Completed、搜索与直接编辑。混合成功/失败的批量修改、移动和恢复给出逐项 revision 冲突与写入结果。 |
| Phase 3 | 真实 PTY 验证 Command Registry、Modal Keymap、各面板焦点与选择、List/Tree/Board/Inspector、日历首页、Task/Project Workspace、Quick Capture、命令面板、Undo。覆盖老键位、`Space` 提示、Unicode、高对比度、窄终端、延迟回复和失效。 |
| Phase 4 | 通过真实入口量化 WorkSchedule、Availability、多个 TimeBlock、周期和例外、重叠检查。分别核对活动期、截止、计划日期、实际占用及 Focus 关联。自动规划生成可审查提案，接受前重新检查冲突。 |
| Phase 5 | 固定 AST/IR 与已发布 revision，实际执行类型化列表、Record、表达式和版本化节点。记录 NodeInstance、Subworkflow、Wait、Join、有界 ForEach、并行、Retry 和错误策略的执行记录。故障注入覆盖 Wait、Approval、Attempt 和副作用前后持久化。核对历史、审计记录、拒绝 stale 写入、恢复去重与 `OutcomeUnknown`。 |
| Phase 6 | 真实创建、更新与完成分别触发 Domain Event。检查 durable journal、Router、Trigger、Subscription 重启复播、去重、循环限制和诊断。用实际容量与租约测资源排队、预算拦截、Wait/Approval 释放 Worker 和 Supervisor 生命周期。 |
| Phase 7 | 用授权范围内的 GitHub/Git/MCP 数据验证 EntityRef、Relation、Context Index 和 Provider。Agent Job 收集相关上下文并给出多操作 ChangeSet 与可审查差异。核对权限、stale revision、Artifact/Evidence，检查无关 Vault 内容的外发边界。 |
| Phase 8 | 同 SHA 大 Vault、迁移验证、安装/升级/卸载、逻辑同步冲突恢复、插件 SDK 与示例、真实日用反馈。macOS ARM64 与 Windows x64 原生实机门禁按事项 28 暂缓，保留事项 26 的平台矩阵和可用证据。 |
| Runtime & Application | 核对 Daemon 宿主职责、Supervisor、Scheduler、WorkspaceService、WorkflowService、ProposalService、Action Registry 分界。CLI/TUI/MCP 适用入口复用命令校验与执行语义。用相同 Revision/History 比对调度结果。故障注入覆盖 Effect Intent/Receipt 与核对恢复，稳定副作用标识、幂等恢复、未知结果保守处理及 stale attempt 拒绝。 |
| 全量回归 | 同 SHA 跑 `cargo xtask check`、示例 Vault、适用 registry/构建验证、独立 CLI/MCP stdio、Daemon/PTY 与隔离 smoke。保留首跑失败与复跑记录，未通过或无法验证的门禁单独列出。 |

## §18 指标和五条旅程

- 使用真实 UI 完成四项操作门禁。普通任务无需 Project，Normal Mode 单键完成，常用切换最多三键，常规修改无需外部编辑器。多层树在创建、重开和恢复后保持正确。
- Release 测量至少 10,000 个 WorkItem。热索引常用查询和输入到可见变化 P95 均须 ≤50 ms。常规渲染以 16.7 ms 为目标。报告各组计时边界、样本、硬件、负载、启动、RSS、写入到投影更新时间。事项 11 的整进程数据和事项 15 的旧 schema PTY 样本用于方法对照。
- 清点并实际执行首批约 15–20 种可用 Workflow 节点，证明类型化集合、Record、Wait/Approval/Attempt 重启处置，以及迁移保留 UUID、引用与执行证据和 fail-closed。

| 旅程 | 同 SHA 的端到端观察点 |
| --- | --- |
| 普通待办 | 快速捕获 → 安排日期 → 完成 → 查历史。关联同一个 UUID。 |
| 科研项目 | 建项目 → 分解 → 依赖 → 安排时间 → Focus → 关联实验产物。核对依赖约束、用时与 Evidence。 |
| 每日规划 | 08:00 触发 → 查询任务与可用时间 → 提案 → 人工确认 → 时间块。核对时区、重复触发、冲突复核和最终预订。 |
| 研究 Workflow | 读实验配置 → 跑脚本 → 校验 → 报告 → Agent 分析 → 审核 → 后续任务。核对等待重启、审批时的 revision、产物和去重。 |
| 代码项目 | 读取 GitHub Issue → 关联项目任务 → 获取代码上下文 → 实现计划 → 记录证据 → 更新状态。核对来源、权限、可审查差异与 revision。 |
