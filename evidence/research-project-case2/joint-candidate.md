# §18 Case 2 联合候选接入断言

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/research-project-case2)。当前复测见[工程手册](../../docs/engineering.md)。

以下为联合候选的验收门槛。`d86fb86` 的观察值见同目录验收报告。用真实 CLI、PTY 或候选已公开的应用入口记录动作与结果。故障注入和时钟可通过候选的测试接缝完成，并由应用入口读回结果。

## 固定输入与 UUID

复用 Case 2 fixture 中的 New York 时区、2026-11-10 工作窗口、10:00–11:00 忙事件、标题、估时、父子关系及实验数据。用创建回执建立别名到 UUID 的映射。`analysis` 的同一个 UUID 必须出现在本次运行的跨项目依赖、两个独立 TimeBlock、Focus、Evidence 和重启回读中。用 #42 的 `71000000-0000-4000-8000-000000000201`、`…0202`、`…0203` 分别作为 `analysis`、`replicate`、`draft` 的可选显式输入，固定同截止的 UUID 次序。如果候选入口分配 UUID，记录实际次序并计算平局结果。用两份独立输入做正常提交与故障分支，跨重建比较规范化引用与合成数据摘要。

## 时间和 Focus

1. 通过应用创建三层 WorkItem 及跨项目 `calibrate → analysis`。验证 `analysis` 从阻塞变为就绪时还保留此边，`replicate` 仍被 `analysis` 阻塞。复用 #43 的显式 Vault 和默认 Daemon 两路拒绝验证。
2. `task_14875a16b2e3` 负责独立 TimeBlock 和 Availability 接入。从新建 Vault 初始化候选排程，旧单 `planned_time` 和旧 WorkUnit 的忙闲块在单独兼容分支运行。先读工作窗口和忙事件。用应用入口录得 `analysis` 的 60 分钟已完成 Focus，保留其 180 分钟估时。以估时减已完成 Focus 求剩余时长。输入 `analysis` 与 `draft` 的 14:00 截止、60 分钟最短块并按 #42 的最早可用时段策略排程。在 #42 的固定 UUID 次序中，预览应给 `analysis` `[09:00,10:00)`、`[11:00,12:00)`，给 `draft` `[13:00,14:00)`，并报告 `replicate` 的依赖阻塞。预览和审阅期间 Vault 文件摘要保持一致。确认后两个 `analysis` 块有不同的块 UUID、准确时区和来源，关联同一 WorkItem。重启读回两个块与 Focus 会话身份，引入这些 Focus 会话前后的 Calendar 忙集合相同。旧 WorkUnit Focus、旧 Busy/Free 块与原生单 `planned_time` 维持各自的兼容语义。
3. 在另一份样本审阅批次后，先由另一个客户端在 `[09:45,10:00)` 创建 Busy Event。即使 `analysis` revision 未变，确认也须在持有写锁时重新求占用并拒绝整批，返回冲突来源与时段。原先无冲突的第二块也不得出现。再用两个基于同一快照且互相重叠的批次复用 #42 的并发审阅样本。固定锁的进入顺序，验证恰一批发布，失败批保持零块。用 `[09:00,10:00)` 和 `[10:00,11:00)` 验证半开边界可接壤。用旧块或提案 revision、发布前故障、发布后未确认持久性分别验证明确的拒绝、整批零发布和需要核对的状态。
4. 原生 Focus 由公开入口启动和停止。核对 Timer 和日报的目标 UUID、Session UUID、时长、开始日和重启后读取。按 #42 再测运行中的 checkpoint 在重启后保留同一目标并进入 `NeedsReview`，未知 UUID、Project UUID 和单活跃会话冲突均返回明确拒绝。

## Workflow Artifact 与 Evidence

1. `task_dbcd4a29a945` 和 `task_1329945cae34` 共用 Case 2 的 `measurements.csv`、`experiment-report.md` 和 `graph.yaml` 生成规则。通过 #44 的公开入口发布并执行真正的 `report.create` Workflow。记录 Run UUID、发布 revision、节点 `report`、步骤位置、成功状态、媒体类型、大小和 SHA-256。下载字节并与重建的 `experiment-report.md` 比较，同时比对节点的 Artifact 元数据及内容摘要。继续跑已固定的 Workflow History 断言以保护兼容读。
2. 通过应用给同一个原生 `analysis` UUID 追加该 Artifact 来源。一次读回应能核对 WorkItem UUID 和新 revision、Run UUID、Workflow revision、节点和内容摘要。重启后读回相同绑定和下载字节，并核对依赖、父子、计划、实际 Focus、正文和已有引用。记录追加前后的 WorkItem 生命周期状态。
3. 提交不存在的 Run、非成功节点、错 Run/节点配对和错误摘要。每例记录真实退出码或类型化结果、诊断、前后 Vault 文件清单摘要与重启后 Evidence 数量。重复追加同一合法来源取得幂等回执并保持单一引用、同一 revision 与文件摘要。用旧 revision 提交另一个合法来源，核对冲突结果及已存在引用。用当前 revision 可正常提交该来源。
4. 在应用追加链路的持久化边界注入可确定的发布前错误。失败后重新打开，目标文件、旧 Evidence、运行/产物和新引用数量应与申请前一致，随后使用新读到的 revision 重试一次并核对只增加一条。单独注入发布已发生但同步结果不确定的错误，记录该结果并先读回核对目标 revision 和引用，再决定重试。已有旧 WorkUnit 的绑定和 `RUN_UUID:STEP` 引用在候选上继续读回。
