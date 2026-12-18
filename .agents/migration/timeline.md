# Orca 事项与工作时间线

事项取自 Chief 的 `bot item list --all` 两页快照。事件序号指向私有包中的 `orca/` 原始导出。正文中的关闭和进行中状态取自同次采样。

| 事项 | 状态 | 标题 | 事件数 | 最近事件 |
| --- | --- | --- | --- | --- |
| #1 | `done` | mcbtodo 项目管理与收尾 | 15 | `e23` |
| #2 | `done` | 修复并验收 mcbtodo systemd smoke 的 Outline 就绪竞态 | 10 | `e38` |
| #3 | `done` | 固化 mcbtodo workflow revision 兼容性与综合 Vault fixture | 5 | `e50` |
| #4 | `done` | 补齐 mcbtodo CLI、备份恢复与性能基线验收 | 5 | `e47` |
| #5 | `done` | 设计 Phase 1 WorkItem 纵向切片 | 6 | `e36` |
| #6 | `done` | 交付 WorkItem 2.0 首个纵向切片：独立任务 | 6 | `e63` |
| #7 | `done` | 确保提案决策绑定已审阅版本 | 4 | `e51` |
| #8 | `done` | 联合验收独立 WorkItem 与现有 Outline Task 捕获 | 5 | `e160` |
| #9 | `done` | 设计 Phase 2 Query Engine 与首个查询切片 | 5 | `e65` |
| #10 | `done` | 修正提案刷新失败与 Applying 操作提示 | 5 | `e71` |
| #11 | `done` | 补测 10,000 个任务的混合 Vault 性能基线 | 5 | `e73` |
| #12 | `done` | 补齐 Phase 0 跨入口 Vault 验收样本 | 5 | `e83` |
| #14 | `done` | 设计 Phase 3 Command Registry 与旧键位兼容 | 6 | `e167` |
| #15 | `done` | 建立 10,000+ WorkItem 的 TUI 输入与渲染基线 | 5 | `e171` |
| #16 | `done` | 设计 Workflow Engine 2.0 的兼容执行切片 | 5 | `e169` |
| #23 | `done` | 交付递归 WorkItem 子任务 | 5 | `e180` |
| #24 | `done` | 提取 WorkerSupervisor 并验证现有执行边界 | 6 | `e195` |
| #25 | `done` | 修复大 Vault 的 Calendar Month 查询失败 | 6 | `e190` |
| #26 | `done` | 核对 Phase 8 的 macOS 与 Windows 实机验收路径 | 5 | `e185` |
| #27 | `done` | 交付 WorkItem 完成、重新打开与 readiness | 5 | `e192` |
| #28 | `waiting` | 提供 Phase 8 原生平台验收资源 | 7 | `e217` |
| #29 | `done` | 交付 WorkItem 估时、计划与 Evidence 查询切片 | 6 | `e213` |
| #30 | `done` | 提取 Scheduler 并解除 Host 对 Worker 槽的依赖 | 6 | `e233` |
| #31 | `done` | 准备 WorkItem 迁移的混合 Vault 验收 fixture | 5 | `e223` |
| #32 | `done` | 合入 Phase 1 所需的历史 Workflow、Inbox 与提案兼容候选 | 5 | `e221` |
| #33 | `planned` | 逐条验收 mcbtodo Phase 0–8 与 §18 硬指标 | 31 | `e439` |
| #34 | `done` | 统一 WorkItem 字段投影与只读 MCP list/get | 5 | `e236` |
| #35 | `done` | 联合验收 Phase 1 Runtime、WorkItem 与兼容切片 | 11 | `e290` |
| #36 | `done` | 实现 Phase 3 Action Registry 首个兼容切片 | 5 | `e238` |
| #37 | `done` | 提取 WorkspaceService 的监听与提醒投影 | 5 | `e242` |
| #38 | `done` | 交付 WorkItem v1 到 v2 的只读迁移预览 | 5 | `e262` |
| #39 | `done` | 联合验收 Daemon Runtime 职责拆分 | 5 | `e257` |
| #40 | `done` | 建立 10,000+ 原生 WorkItem 的可复跑性能测试集 | 6 | `e270` |
| #41 | `done` | 将 Workflow 运行与审批迁入 Application 服务 | 5 | `e292` |
| #42 | `done` | 核对 Phase 4 时间管理接入点与验收样本 | 5 | `e283` |
| #43 | `done` | 交付原生 WorkItem 跨项目依赖编辑 | 5 | `e294` |
| #44 | `planned` | 交付原生 WorkItem 的 Workflow 绑定与产物 Evidence | 3 | `e438` |
| #45 | `done` | 固化 Phase 6 事件重放与资源调度验收样本 | 5 | `e309` |
| #46 | `done` | 交付 Phase 2 共享 WorkItem 查询首个切片 | 5 | `e322` |
| #47 | `done` | 交付 WorkItem v1 到 v2 显式迁移 | 5 | `e324` |
| #48 | `done` | 将 Proposal 核心用例移入 Application | 4 | `e313` |
| #50 | `done` | 将版本化 Action Registry 接入 Workflow Application | 4 | `e326` |
| #51 | `done` | 交付 Phase 2 持久化 Saved Views | 5 | `e334` |
| #52 | `done` | 交付 Workflow Action 意图、回执与崩溃恢复 | 5 | `e341` |
| #53 | `done` | 交付 Phase 2 WorkItem 应用内编辑与搜索 | 4 | `e344` |
| #54 | `done` | 交付 Phase 2 WorkItem 批量操作、移动及恢复 | 5 | `e351` |
| #55 | `done` | 联合验收 Phase 2 查询、批量和迁移 | 6 | `e364` |
| #56 | `done` | 交付 Phase 3 Command Registry 首个兼容切片 | 6 | `e366` |
| #57 | `done` | 交付 Phase 3 Modal Keymap、命令提示与 Palette | 6 | `e400` |
| #58 | `done` | 交付 Phase 3 日历、任务与项目多面板工作区 | 18 | `e444` |
| #59 | `in_progress` | 联合验收 Phase 3 TUI 与个人待办 | 8 | `e453` |
| #60 | `in_progress` | 交付 Phase 4 工作时段、独立 TimeBlock 与可用时间 | 8 | `e460` |
| #61 | `planned` | 交付 Phase 5 Workflow v2 版本化 IR 与类型化查询 | 6 | `e425` |
| #62 | `done` | 固化 §18 Case 5 代码项目验收样本 | 5 | `e395` |
| #63 | `done` | 固化 §18 Case 4 研究工作流验收样本 | 10 | `e419` |
| #64 | `done` | 固化 Phase 5 可运行 Workflow 节点验收矩阵 | 5 | `e426` |
| #65 | `done` | 固化 §18 Case 2 科研项目验收样本 | 5 | `e440` |
| #66 | `done` | 固化 §18 Case 3 每日自动规划验收样本 | 5 | `e441` |
| #67 | `done` | 固化 Phase 8 Linux 安装、升级与卸载验收 | 6 | `e462` |
| #68 | `done` | 交付 Phase 8 逻辑同步协议首个可运行切片 | 6 | `e467` |
| #69 | `done` | 定位并修复迁移回滚测试的并行失败 | 6 | `e458` |
| #70 | `in_progress` | 迁移 mcbtodo 代码、验收材料与 Orca 开发记录到新设备 | 3 | `e465` |

## 事项状态事件

共采集 390 条历史事件。这里保留状态变化及时间，评论、链接正文与原始项目邮件随私有包迁移。

| 事项 | 事件 | 时间 | 变化 |
| --- | --- | --- | --- |
| #1 | `e3` | 2026-11-24T05:19:11+00:00 | `planned → in_progress` |
| #1 | `e23` | 2026-11-24T05:56:08+00:00 | `in_progress → done` |
| #2 | `e15` | 2026-11-24T05:42:05+00:00 | `planned → in_progress` |
| #2 | `e38` | 2026-11-24T07:43:05+00:00 | `in_progress → done` |
| #3 | `e41` | 2026-11-24T07:43:51+00:00 | `planned → in_progress` |
| #3 | `e50` | 2026-11-24T07:55:59+00:00 | `in_progress → done` |
| #4 | `e34` | 2026-11-24T06:34:17+00:00 | `planned → in_progress` |
| #4 | `e47` | 2026-11-24T07:50:51+00:00 | `in_progress → done` |
| #5 | `e26` | 2026-11-24T05:59:27+00:00 | `planned → in_progress` |
| #5 | `e36` | 2026-11-24T07:43:05+00:00 | `in_progress → done` |
| #6 | `e32` | 2026-11-24T06:34:17+00:00 | `planned → in_progress` |
| #6 | `e63` | 2026-11-24T08:03:58+00:00 | `in_progress → done` |
| #7 | `e44` | 2026-11-24T07:46:10+00:00 | `planned → in_progress` |
| #7 | `e51` | 2026-11-24T07:56:00+00:00 | `in_progress → done` |
| #8 | `e62` | 2026-11-24T08:02:52+00:00 | `planned → in_progress` |
| #8 | `e160` | 2026-11-25T06:27:54+00:00 | `in_progress → done` |
| #9 | `e54` | 2026-11-24T07:56:24+00:00 | `planned → in_progress` |
| #9 | `e65` | 2026-11-24T08:04:34+00:00 | `in_progress → done` |
| #10 | `e57` | 2026-11-24T07:58:02+00:00 | `planned → in_progress` |
| #10 | `e71` | 2026-11-24T08:09:11+00:00 | `in_progress → done` |
| #11 | `e60` | 2026-11-24T07:59:07+00:00 | `planned → in_progress` |
| #11 | `e73` | 2026-11-24T08:09:11+00:00 | `in_progress → done` |
| #12 | `e68` | 2026-11-24T08:06:23+00:00 | `planned → in_progress` |
| #12 | `e83` | 2026-11-24T08:14:50+00:00 | `in_progress → done` |
| #14 | `e78` | 2026-11-24T08:10:31+00:00 | `planned → in_progress` |
| #14 | `e166` | 2026-11-25T06:33:11+00:00 | `in_progress → done` |
| #15 | `e81` | 2026-11-24T08:12:10+00:00 | `planned → in_progress` |
| #15 | `e171` | 2026-11-25T06:39:50+00:00 | `in_progress → done` |
| #16 | `e86` | 2026-11-24T08:15:50+00:00 | `planned → in_progress` |
| #16 | `e169` | 2026-11-25T06:39:30+00:00 | `in_progress → done` |
| #23 | `e158` | 2026-11-25T06:25:27+00:00 | `planned → in_progress` |
| #23 | `e180` | 2026-11-25T06:53:48+00:00 | `in_progress → done` |
| #24 | `e163` | 2026-11-25T06:28:16+00:00 | `planned → in_progress` |
| #24 | `e195` | 2026-11-25T07:34:18+00:00 | `in_progress → done` |
| #25 | `e174` | 2026-11-25T06:40:45+00:00 | `planned → in_progress` |
| #25 | `e190` | 2026-11-25T07:21:04+00:00 | `in_progress → done` |
| #26 | `e178` | 2026-11-25T06:52:29+00:00 | `planned → in_progress` |
| #26 | `e185` | 2026-11-25T07:04:45+00:00 | `in_progress → done` |
| #27 | `e183` | 2026-11-25T06:54:09+00:00 | `planned → in_progress` |
| #27 | `e192` | 2026-11-25T07:31:32+00:00 | `in_progress → done` |
| #28 | `e188` | 2026-11-25T07:14:26+00:00 | `planned → needs_you` |
| #28 | `e211` | 2026-11-25T08:04:18+00:00 | `needs_you → in_progress` |
| #28 | `e217` | 2026-11-25T08:09:36+00:00 | `in_progress → waiting` |
| #29 | `e197` | 2026-11-25T07:41:38+00:00 | `planned → in_progress` |
| #29 | `e213` | 2026-11-25T08:07:33+00:00 | `in_progress → done` |
| #30 | `e200` | 2026-11-25T07:50:35+00:00 | `planned → in_progress` |
| #30 | `e219` | 2026-11-25T08:24:38+00:00 | `in_progress → done` |
| #31 | `e204` | 2026-11-25T07:52:19+00:00 | `planned → in_progress` |
| #31 | `e223` | 2026-11-25T08:27:53+00:00 | `in_progress → done` |
| #32 | `e207` | 2026-11-25T07:53:57+00:00 | `planned → in_progress` |
| #32 | `e221` | 2026-11-25T08:25:35+00:00 | `in_progress → done` |
| #34 | `e215` | 2026-11-25T08:08:29+00:00 | `planned → in_progress` |
| #34 | `e236` | 2026-11-25T12:42:33+00:00 | `in_progress → done` |
| #35 | `e226` | 2026-11-25T08:30:06+00:00 | `planned → in_progress` |
| #35 | `e244` | 2026-11-25T12:46:01+00:00 | `in_progress → planned` |
| #35 | `e265` | 2026-11-25T12:57:19+00:00 | `planned → in_progress` |
| #35 | `e290` | 2026-11-25T13:15:38+00:00 | `in_progress → done` |
| #36 | `e229` | 2026-11-25T08:34:17+00:00 | `planned → in_progress` |
| #36 | `e238` | 2026-11-25T12:44:19+00:00 | `in_progress → done` |
| #37 | `e232` | 2026-11-25T08:37:15+00:00 | `planned → in_progress` |
| #37 | `e242` | 2026-11-25T12:46:01+00:00 | `in_progress → done` |
| #38 | `e248` | 2026-11-25T12:46:11+00:00 | `planned → in_progress` |
| #38 | `e262` | 2026-11-25T12:57:13+00:00 | `in_progress → done` |
| #39 | `e246` | 2026-11-25T12:46:11+00:00 | `planned → in_progress` |
| #39 | `e257` | 2026-11-25T12:55:28+00:00 | `in_progress → done` |
| #40 | `e251` | 2026-11-25T12:49:04+00:00 | `planned → in_progress` |
| #40 | `e270` | 2026-11-25T13:01:01+00:00 | `in_progress → done` |
| #41 | `e259` | 2026-11-25T12:55:32+00:00 | `planned → in_progress` |
| #41 | `e292` | 2026-11-25T13:15:38+00:00 | `in_progress → done` |
| #42 | `e267` | 2026-11-25T12:57:59+00:00 | `planned → in_progress` |
| #42 | `e283` | 2026-11-25T13:09:49+00:00 | `in_progress → done` |
| #43 | `e273` | 2026-11-25T13:01:28+00:00 | `planned → in_progress` |
| #43 | `e294` | 2026-11-25T13:15:38+00:00 | `in_progress → done` |
| #45 | `e287` | 2026-11-25T13:11:18+00:00 | `planned → in_progress` |
| #45 | `e309` | 2026-11-27T06:02:01+00:00 | `in_progress → done` |
| #46 | `e303` | 2026-11-25T13:15:59+00:00 | `planned → in_progress` |
| #46 | `e322` | 2026-11-27T06:28:04+00:00 | `in_progress → done` |
| #47 | `e299` | 2026-11-25T13:15:59+00:00 | `planned → in_progress` |
| #47 | `e324` | 2026-11-27T06:28:04+00:00 | `in_progress → done` |
| #48 | `e301` | 2026-11-25T13:15:59+00:00 | `planned → in_progress` |
| #48 | `e313` | 2026-11-27T06:17:54+00:00 | `in_progress → done` |
| #50 | `e316` | 2026-11-27T06:18:29+00:00 | `planned → in_progress` |
| #50 | `e326` | 2026-11-27T06:38:32+00:00 | `in_progress → done` |
| #51 | `e320` | 2026-11-27T06:26:23+00:00 | `planned → in_progress` |
| #51 | `e334` | 2026-11-27T06:51:24+00:00 | `in_progress → done` |
| #52 | `e329` | 2026-11-27T06:38:48+00:00 | `planned → in_progress` |
| #52 | `e341` | 2026-11-27T07:10:36+00:00 | `in_progress → done` |
| #53 | `e337` | 2026-11-27T06:52:25+00:00 | `planned → in_progress` |
| #53 | `e344` | 2026-11-27T07:22:56+00:00 | `in_progress → done` |
| #54 | `e347` | 2026-11-27T07:23:09+00:00 | `planned → in_progress` |
| #54 | `e351` | 2026-11-28T06:59:56+00:00 | `in_progress → done` |
| #55 | `e354` | 2026-11-28T07:00:03+00:00 | `planned → in_progress` |
| #55 | `e364` | 2026-11-28T07:58:42+00:00 | `in_progress → done` |
| #56 | `e362` | 2026-11-28T07:27:04+00:00 | `planned → in_progress` |
| #56 | `e366` | 2026-11-28T08:16:27+00:00 | `in_progress → done` |
| #57 | `e369` | 2026-11-29T03:33:02+00:00 | `planned → in_progress` |
| #57 | `e400` | 2026-11-29T04:06:01+00:00 | `in_progress → done` |
| #58 | `e377` | 2026-11-29T03:41:01+00:00 | `planned → in_progress` |
| #58 | `e403` | 2026-11-29T04:06:39+00:00 | `in_progress → waiting` |
| #58 | `e410` | 2026-11-29T04:09:38+00:00 | `waiting → in_progress` |
| #58 | `e444` | 2026-11-29T04:41:37+00:00 | `in_progress → done` |
| #59 | `e450` | 2026-11-29T04:42:39+00:00 | `planned → in_progress` |
| #60 | `e380` | 2026-11-29T03:42:19+00:00 | `planned → in_progress` |
| #60 | `e391` | 2026-11-29T04:00:27+00:00 | `in_progress → planned` |
| #60 | `e460` | 2026-11-30T05:31:40+00:00 | `planned → in_progress` |
| #61 | `e383` | 2026-11-29T03:43:29+00:00 | `planned → in_progress` |
| #61 | `e393` | 2026-11-29T04:01:13+00:00 | `in_progress → planned` |
| #62 | `e386` | 2026-11-29T03:48:42+00:00 | `planned → in_progress` |
| #62 | `e395` | 2026-11-29T04:03:17+00:00 | `in_progress → done` |
| #63 | `e398` | 2026-11-29T04:03:44+00:00 | `planned → in_progress` |
| #63 | `e405` | 2026-11-29T04:06:39+00:00 | `in_progress → waiting` |
| #63 | `e413` | 2026-11-29T04:12:09+00:00 | `waiting → in_progress` |
| #63 | `e419` | 2026-11-29T04:22:12+00:00 | `in_progress → done` |
| #64 | `e408` | 2026-11-29T04:08:35+00:00 | `planned → in_progress` |
| #64 | `e426` | 2026-11-29T04:26:06+00:00 | `in_progress → done` |
| #65 | `e423` | 2026-11-29T04:23:42+00:00 | `planned → in_progress` |
| #65 | `e440` | 2026-11-29T04:39:35+00:00 | `in_progress → done` |
| #66 | `e430` | 2026-11-29T04:28:35+00:00 | `planned → in_progress` |
| #66 | `e441` | 2026-11-29T04:39:35+00:00 | `in_progress → done` |
| #67 | `e434` | 2026-11-29T04:34:10+00:00 | `planned → in_progress` |
| #67 | `e462` | 2026-11-30T05:37:30+00:00 | `in_progress → done` |
| #68 | `e448` | 2026-11-29T04:42:39+00:00 | `planned → in_progress` |
| #68 | `e467` | 2026-11-30T05:42:38+00:00 | `in_progress → done` |
| #69 | `e452` | 2026-11-29T04:42:39+00:00 | `planned → in_progress` |
| #69 | `e458` | 2026-11-30T05:26:32+00:00 | `in_progress → done` |
| #70 | `e465` | 2026-11-30T05:38:54+00:00 | `planned → in_progress` |

## 两个项目 Run

主 Run `run_dcc381bd56bd` 有 94 条任务、88 条 worker 记录、196 封邮件与 0 个 gate。独立 Run `run_5a5cb7d66b8f` 有 1 条任务、1 条 worker 记录与 0 个 gate。`New messages` 是该 Run 中的协调记录。

| 任务 | 状态 | 依赖 | 标题 | 派工 | 交付主题 |
| --- | --- | --- | --- | --- | --- |
| `task_d18f339e015f` | `completed` | — | 审计 mcbtodo 的测试与验收状态，聚焦提案决策命令、快捷键、重复按键、上下文恢复、workspace smoke 和示例 Vault。只读检查，不修... | `—` | 测试审计完成，systemd smoke 稳定失败 |
| `task_be3fc27454d6` | `completed` | — | 审计 mcbtodo 当前实现，聚焦提案决策命令的代码结构、状态流转、命令解析和详情上下文恢复。只读检查，不修改文件，不提交。 | `—` | Proposal decision audit complete |
| `task_86154bd9c23e` | `completed` | — | 从产品和发布管理角度审查 mcbtodo 当前状态，重点分析提案决策功能的用户流程、命令与快捷键一致性、文档完整性、发布前阻塞项和下一阶段任务。只读检查，... | `—` | 产品发布审计完成 |
| `task_1af109e7bb3b` | `completed` | — | 基于当前 mcbtodo main 的固定提交 a429008，执行 Phase 0 基线规划，只读检查，不修改文件、不提交、不创建标签、不启动其他代理。... | `—` | Phase 0 基线规划已收口 |
| `task_ebf395e9ddc1` | `completed` | — | 只读诊断 mcbtodo 的 systemd smoke 阻塞，基于固定提交 a429008。重点检查 xtask/src/systemd_smoke.r... | `—` | a429008 systemd smoke 只读诊断完成 |
| `task_e205f0e6a735` | `completed` | — | 你负责 mcbtodo Phase 1 WorkItem 纵向切片的只读设计，不得修改文件、提交、建 tag、发布或启动其他代理。固定基线为 a42900... | `—` | Phase 1 WorkItem 只读设计与验收矩阵 |
| `task_5f49c69c5e89` | `completed` | — | 在隔离工作树修复并验收 Outline 竞态 | `—` | Outline Task 捕获和 systemd 重开验收通过 |
| `task_e984eb3b7b3c` | `completed` | — | 实现 mcbtodo WorkItem 2.0 第一个用户可用的纵向切片。在独立工作树固定基线 a429008d03c11e425aaf3b9b6039a... | `—` | WorkItem 2.0 独立捕获切片已提交 8f068ae |
| `task_1c40bb87d313` | `completed` | — | 执行 mcbtodo Phase 0 基线验收，在隔离工作树固定 a429008d03c11e425aaf3b9b6039a5a93baa5244。复用以... | `—` | Phase 0 基线验收完成（a429008） |
| `task_a7e71e21ae8e` | `completed` | — | 固化 workflow revision 兼容性与综合 Vault fixture | `—` | 事项 3 历史 workflow 兼容与回归已完成 |
| `task_24316dfc70fc` | `completed` | — | 修复提案审阅版本一致性 | `—` | 提案审阅版本修复已提交并通过验证 |
| `task_94db9e862d4d` | `completed` | task_e984eb3b7b3c, task_5f49c69c5e89 | 联合验收独立 WorkItem 与现有 Outline Task 捕获 | `—` | 事项 8 集成验收通过 |
| `task_c9071c6c33c6` | `completed` | task_94db9e862d4d | 交付递归 WorkItem 子任务 | `—` | 递归 WorkItem 本地候选已验收 |
| `task_612174e3e05b` | `completed` | task_c9071c6c33c6 | 交付 WorkItem 完成、重开与 readiness | `—` | WorkItem 生命周期与 readiness 验收通过 |
| `task_fd2d06edfeac` | `completed` | task_612174e3e05b | 统一 WorkItem 估时、计划与 Evidence 读取 | `—` | Phase 1 WorkItem 兼容读取验收通过 |
| `task_8e23fd9791e7` | `completed` | task_fd2d06edfeac, task_a7e71e21ae8e | 交付 WorkItem 只读迁移预览 | `—` | WorkItem 只读迁移预览已提交并通过验收 |
| `task_0ecbe16bf45e` | `completed` | — | 设计 Phase 2 共享 WorkItem Query Engine | `—` | Phase 2 首个查询切片设计完成 |
| `task_bb55535fc202` | `completed` | — | 修正提案列表刷新失败与 Applying 状态决策 | `—` | Item 1 修复及验收通过 |
| `task_75585e139846` | `completed` | — | 补测 10,000 个任务的混合 Vault 性能基线 | `—` | Phase 0 混合 Vault 性能基线完成 |
| `task_131ed914cf03` | `completed` | task_8e23fd9791e7, task_bb55535fc202 | 汇总验收 Phase 1 WorkItem 本地候选 | `—` | Phase 1 只读联合候选验收通过 |
| `task_cd63e960916f` | `completed` | task_131ed914cf03, task_0ecbe16bf45e | 交付共享 WorkItem 查询首个切片 | `—` | 完成 #46 共享 WorkItem 查询候选 |
| `task_9028bd1e5492` | `completed` | task_a7e71e21ae8e, task_1c40bb87d313 | 补齐 Phase 0 跨入口 Vault 验收样本 | `—` | Phase 0 Inbox Vault 旅程已通过 |
| `task_5a4679428e07` | `completed` | task_131ed914cf03 | 交付 WorkItem v1 到 v2 显式迁移 | `—` | 完成 #47 WorkItem 显式迁移 |
| `task_d1cf632911f1` | `completed` | task_cd63e960916f | 交付持久化 Saved Views | `—` | Saved Views 候选已提交并通过 PTY 验证 |
| `task_44db5a493c3f` | `completed` | task_d1cf632911f1 | 交付 WorkItem 应用内编辑与搜索 | `—` | WorkItem 编辑和搜索已提交 |
| `task_c5433c465e59` | `completed` | task_44db5a493c3f | 交付 WorkItem 批量操作、移动及恢复 | `—` | Delivered WorkItem batch operations, structural moves, and recovery |
| `task_5275b95b1392` | `completed` | task_bb55535fc202, task_e984eb3b7b3c | 设计 Phase 3 Command Registry 的首个兼容切片 | `—` | Phase 3 命令注册表设计完成 |
| `task_123a95843553` | `completed` | task_c5433c465e59, task_5a4679428e07 | 联合验收 Phase 2 查询和待办操作 | `—` | Phase 2 joint acceptance complete (d49dd1f) |
| `task_28ca6a35bf3d` | `completed` | task_123a95843553, task_5275b95b1392 | 交付 Phase 3 Command Registry 首个兼容切片 | `—` | Phase 3 Proposal 注册表切片通过验收 |
| `task_922dd22866f1` | `completed` | task_75585e139846 | 建立大 Vault TUI 输入与渲染基准 | `—` | 固定基线 TUI 性能证据已完成 |
| `task_fe323b757c1a` | `completed` | task_28ca6a35bf3d | 交付 Phase 3 Modal Keymap 与命令提示 | `—` | Delivered Phase 3 Modal Keymap and Command Hints (fdc5bed / 6d6f7a6) |
| `task_85e5c22730af` | `completed` | task_fe323b757c1a | 交付 Phase 3 多面板任务与项目工作区 | `—` | #58 合流候选 a8b8dac 已通过验收 |
| `task_72d5997d47fa` | `completed` | task_85e5c22730af, task_922dd22866f1 | 联合验收 Phase 3 TUI Workspace | `—` | Phase 3 TUI 联合验收完成 |
| `task_7fa6ff44a10a` | `completed` | task_9028bd1e5492, task_0ecbe16bf45e | 设计 Workflow Engine 2.0 的兼容执行切片 | `—` | 事项 16 只读设计完成 |
| `task_20a0f0b2343c` | `completed` | task_9028bd1e5492 | 提取 WorkerSupervisor 并验证现有执行边界 | `—` | WorkerSupervisor 候选完成 |
| `task_41bfcc4062ec` | `completed` | task_20a0f0b2343c | 提取 Scheduler 并解除 Host 对 Worker 槽的依赖 | `—` | Scheduler 提取与验收通过 |
| `task_4c2240a401d8` | `completed` | task_41bfcc4062ec | 提取 WorkspaceService 的监听与提醒投影 | `—` | WorkspaceService 固定候选已复跑 |
| `task_efc53773b92b` | `completed` | task_4c2240a401d8 | 联合验收 Daemon Runtime 职责拆分 | `—` | Runtime Phase 1 联合验收通过 |
| `task_6cb9f0cdde22` | `completed` | task_efc53773b92b | 迁移 Workflow 运行与审批到 Application 服务 | `—` | Workflow Application #41 验收通过 |
| `task_347032128876` | `completed` | task_6cb9f0cdde22, task_bb55535fc202 | 将 Proposal 核心语义移入 Application | `—` | #48 Proposal Application 验收通过 |
| `task_a6e1e0863712` | `completed` | task_347032128876, task_7fa6ff44a10a | 实现版本化 Action Registry 与两个扩展示例 | `—` | Action Registry 已提交并通过兼容验证 |
| `task_d8f7404afa5f` | `completed` | task_a6e1e0863712 | 实现可核对的动作意图与崩溃恢复 | `—` | Recoverable Task receipts verified |
| `task_40dde0559441` | `ready` | task_d8f7404afa5f, task_72d5997d47fa | 统一 TUI 后台投影与 Message Update Effect | `—` |  |
| `task_49853fdbbc50` | `pending` | task_40dde0559441, task_5a4679428e07 | 联合验收产品与 Runtime 两条候选分支 | `—` |  |
| `task_14875a16b2e3` | `pending` | task_49853fdbbc50 | Phase 4 · WorkSchedule、TimeBlock 与共享可用时间查询 | `—` |  |
| `task_fd6e0bfcdf7c` | `pending` | task_14875a16b2e3 | Phase 4 · 时间安排提案与冲突重检 | `—` |  |
| `task_43ff5085a901` | `pending` | task_fd6e0bfcdf7c | Phase 5 · 版本化 Workflow IR、类型与表达式 | `—` |  |
| `task_8a2cf77b7b97` | `pending` | task_43ff5085a901 | Phase 5 · NodeInstance 与可恢复控制流 | `—` |  |
| `task_59532f0be1f4` | `pending` | task_8a2cf77b7b97 | 联合验收 Phase 5 Workflow Engine 2.0 | `—` |  |
| `task_a7226fe3ffab` | `pending` | task_59532f0be1f4 | Phase 6 · Durable Event Journal、Router 与 Trigger | `—` |  |
| `task_61b12526360b` | `pending` | task_a7226fe3ffab | Phase 6 · Resource Registry、Lease 与预算验收 | `—` |  |
| `task_a2670d21ce63` | `pending` | task_61b12526360b | Phase 7 · 项目 Context Index 与 GitHub/Git/MCP Provider | `—` |  |
| `task_33e775351ffa` | `pending` | task_a2670d21ce63 | Phase 7 · Agent Job 与权限约束的上下文组装 | `—` |  |
| `task_757d0bd496aa` | `pending` | task_33e775351ffa | Phase 7 · 可审查多操作 ChangeSet 与应用验收 | `—` |  |
| `task_d3216b17adf6` | `pending` | task_757d0bd496aa | Phase 8 · 平台、安装、逻辑同步与插件 SDK | `—` |  |
| `task_fb2d50a78289` | `pending` | task_757d0bd496aa, task_922dd22866f1 | Phase 8 · 10,000+ WorkItem 与迁移性能验收 | `—` |  |
| `task_1329945cae34` | `pending` | task_d3216b17adf6, task_fb2d50a78289 | 以真实入口验收 §18 五条端到端旅程 | `—` |  |
| `task_144e41d0235b` | `pending` | task_1329945cae34 | 逐条审计 Phase 0–8 与 §18 硬指标 | `—` |  |
| `task_0742b0ce141f` | `completed` | task_922dd22866f1 | 修复大 Vault 的 Calendar Month 查询失败 | `—` | 事项 25 已修复并通过真实 Daemon/PTY 验收 |
| `task_f582cdf930e3` | `completed` | — | 核对 Phase 8 的 macOS 与 Windows 实机验收路径 | `—` | Phase 8 平台只读预检完成 |
| `task_40fa76b4f945` | `completed` | — | 交付 WorkItem 估时、计划与 Evidence 查询切片 | `—` | Item 29 已交付并通过 CLI/PTY 验收 |
| `task_77af81417110` | `completed` | — | 准备 Phase 1 WorkItem 迁移兼容性验收 fixture。你负责事项 31。 | `—` | 事项 31 验收 fixture 已交付 |
| `task_9236c7b356d5` | `completed` | — | 合入 Phase 1 所需的历史 Workflow、Inbox 与提案兼容候选，负责事项 32。 | `—` | 事项 32 兼容集成通过 |
| `task_46d7fbd09a71` | `failed` | — | 在 mcbtodo 项目中执行 Phase 1 联合只读验收。目标是把 WorkItem 生命周期、递归层级、估时/计划/Evidence、WorkerS... | `—` | Phase 1 联合验收已完成，未通过全项 |
| `task_70c445517498` | `completed` | — | 在 mcbtodo 项目中实现 Phase 3 Action Registry 的首个兼容代码切片。先读取当前仓库、已有 Phase 3 Registry... | `—` | Action Registry 兼容切片通过本地验收 |
| `task_a3dfa0d7a559` | `completed` | task_fd2d06edfeac, task_75585e139846 | 建立 10,000+ 原生 WorkItem 的可复跑性能测试集 | `—` | 事项 #40 已通过合成 Vault 与产品读取验收 |
| `task_584a2c271c93` | `completed` | — | 预检 Phase 4 时间管理与验收样本 | `—` | Orca #42 Phase 4 时间管理预检完成 |
| `task_6ed44cdfe80f` | `completed` | — | 交付原生 WorkItem 跨项目依赖编辑 | `—` | 原生 WorkItem 跨项目依赖候选已验证 |
| `task_dbcd4a29a945` | `pending` | task_59532f0be1f4 | 交付原生 WorkItem 的 Workflow 绑定与产物 Evidence | `—` |  |
| `task_0f487fa5fe16` | `completed` | — | 固化 Phase 6 事件重放与资源调度验收样本 | `—` | #45 Phase 6 验收基线已固化 |
| `task_667b62409b2a` | `completed` | — | 固定 #52 验收候选 | `—` | #52 本地候选已固定并复跑 |
| `task_78317d9313a9` | `completed` | — | New messages | `—` | Completed #54 cross-filter multi-select acceptance |
| `task_4123e8531d2f` | `completed` | — | New messages | `—` | Phase 2 joint acceptance complete with #43/#25/#49 (e77e4b7) |
| `task_67a99b9545c8` | `completed` | — | 预先实现 #56 Command Registry 兼容切片 | `—` | Phase 3 Command Registry proposal slice candidate ready (37d4592 on f20bdea) |
| `task_3652788d07df` | `completed` | — | 交付 Phase 3 日历异步读取切片 | `—` | Calendar 异步读取切片已交付 |
| `task_7a6c227dd3d5` | `completed` | — | New messages | `—` | QueryCache Vault rebind fix and re-verification complete (a2a6d51) |
| `task_1018ff7789b3` | `completed` | — | New messages | `—` | Startup seed ABA fix and #25 historical-month evidence complete (c478225) |
| `task_b504c1ee1eef` | `completed` | — | New messages | `—` | Fixed QueryCache concurrent watcher-drain stale publish race (2f7863d / d86fb86) |
| `task_e26bfffc5c96` | `completed` | — | New messages | `—` | Recorded §18 preflight boundary and follow-up acceptance gap |
| `task_ffddd922fc65` | `completed` | — | 交付 §18 Case 1 的原生 WorkItem 完成历史 | `—` | 原生 WorkItem 完成历史已通过双路验收 |
| `task_956d3075a8bf` | `completed` | — | 实现日历首页自适应分栏切片 | `—` | 完成 #58 日历分栏本地候选 |
| `task_d9fd2d1ac128` | `completed` | — | 实现 Phase 4 排程领域计算 | `—` | Phase 4 scheduling domain delivered (b1a4e1d9303047fa87a02f7e8bdff6c23add1dfd) |
| `task_d18e600ad0ce` | `completed` | — | 实现 Workflow v2 类型与真实 WorkItem Query 适配 | `—` | Delivered Workflow v2 typed system, restricted expressions, and read-only work.query@1 adapter |
| `task_9e724cb2fecb` | `completed` | — | 固定 Phase 7 Context 与 §18 Case 5 的离线样本 | `—` | Delivered #62 Phase 7 & §18 Case 5 offline synthetic fixture, verifier, and acceptance report |
| `task_48f57aa57137` | `completed` | — | New messages | `—` | Archived #57 dual-route single-key completion PTY matrix & §18 hardening (4dd4a68 / 6a5189c) |
| `task_e1e9794b2edf` | `completed` | — | 固化 Phase 5 与 §18 Case 4 研究工作流验收样本 | `—` | Case 4 基线七步通过，双次重建一致 |
| `task_61657065008f` | `completed` | — | 固化可运行 Workflow 节点验收矩阵 | `—` | #64 基线节点验收已归档 |
| `task_86ff0b7f5050` | `completed` | — | 固化 §18 Case 2 科研项目验收样本 | `—` | §18 Case 2 两次离线复跑通过并归档 |
| `task_6540c7956e62` | `completed` | — | 固化 §18 Case 3 每日自动规划验收样本 | `—` | Case 3 固定基线及六步验收样本已交付 |
| `task_564a80274bce` | `completed` | — | 固化 Phase 8 隔离 Linux 安装生命周期复跑 | `—` | #67 Linux 安装回放与证据已归档 |
| `task_15cefd52978c` | `completed` | — | 交付 Phase 8 逻辑同步协议首个可运行切片 | `—` | Phase 8 离线交换切片验收通过 |
| `task_5d78384c5e53` | `completed` | — | 定位并修复迁移回滚测试的并行失败 | `—` | Vault 并行回滚回归已修复并复验 |
| `task_04535e61fe65` | `completed` | — | 接入 Phase 4 排程持久化与 CLI 产品入口 | `—` | Phase 4 排程产品入口已交付 |
| `task_1052bc9a5b6a` | `dispatched` | — | 迁移 mcbtodo 到新设备并验证远端恢复 | `ctx_a4dcdb4971ab` |  |
| `task_de6ad9231fe3` | `completed` | — | 修复 mcbtodo TUI 日历进入日期后无法返回来源视图的导航问题（隔离工作树复现、修复、无 Daemon 真实 PTY 验收与本地提交）。 | `—` | Fixed mcbtodo TUI calendar Esc back navigation (bfe3384f) |
