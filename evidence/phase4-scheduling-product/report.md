# Phase 4 排程产品入口 · #60

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase4-scheduling-product)。当前复测见[工程手册](../../docs/engineering.md)。

正式任务 `task_14875a16b2e3`。独立 Orca 工作树从排程领域提交
`b1a4e1d9303047fa87a02f7e8bdff6c23add1dfd` 开始，其父提交为
`8518291289b79f4d3c6bf3c532b9f57cc331598a`。所有运行使用合成 Vault 和临时本地 Daemon。

## 真实入口验证

[`replay.mjs`](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase4-scheduling-product/replay.mjs) 以 #42 的 `expected.md`、#65 的 `joint-candidate.md`
和 #66 的 `case.json` 与 Vault 输入为基准。每次 CLI 调用都另起进程。脚本按路径与
SHA-256 对照业务文件，跳过 `.mcbtodo-vault.lock`。

| 档案场景 | 实际断言 |
| --- | --- |
| #42 单目标多块 | 原生 WorkItem `…0005` 的块 `…0101`、`…0102` 在另一个进程读回。移动 `…0102` 后 `…0101` 内容及 revision 保持。旧 revision 拒绝。取消后退出现役日历且保留块记录。WorkItem 原 revision 保持。缺少 `--yes` 时确认退出失败。 |
| #42 忙闲与业务日期 | 纽约 2026-11-10 工作时段为 09:00–12:00、13:00–17:00，读出 270 分钟可用。10:30–13:45 的查询读回 11:00–12:00、13:30–13:45。Free 不抵销 Busy，原生 `planned_time` 与旧嵌入 Busy 重合只扣一次。活动期、截止与日期型发生项作为非占用标记返回。旧日历与 legacy Markdown 保持原语义及字节。 |
| #42 DST、午夜、例外 | 纽约春季缺口拒绝显式无效 offset，周期 `skip` 无发生，`next_valid` 为 03:00–04:00。秋季两次 01:30 保留各自 offset 和 fold，两个实际一小时块可接壤。跨午夜与恰在午夜结束分别覆盖两日和一日。周系列 `…0110` 的跳过和移至 12:00–13:00 在新进程读回，后者保留原发生键。 |
| #42 旧 Focus | 临时 Daemon 经 CLI 创建、停止旧 WorkUnit 会话，重复开始同一目标复用会话。用合成 SQLite 值固定跨午夜的历史时钟，重启读回原会话 UUID 和目标。日报在开始日 2026-11-09 报 1200 秒，2026-11-10 为 0。CLI 直读与已有 Daemon 日历查询相同，Focus 前后可用时间相同。 |
| #65 两客户端审批 | A、B 都预览后，A 先确认，B 的两块整批拒绝，返回 `standalone_time_block` 冲突来源且无字节变化。同批相交拒绝，半开接壤可提交。独立场景中用 `calendar import-ical` 在预览后插入 Busy 活动，目标 revision 未变但 B 仍整批拒绝。目标正文变化及 WorkSchedule revision 变化各有独立 stale 对照。Rust 回归检查非阻塞提交在写锁被占时返回 `WouldBlock`，检查最终复核失败后暂存目录清理。 |
| #66 Case 3 日期窗口 | 2026-03-08 纽约 09:00–11:00 工作窗减去 09:00–10:00 Busy，仅有 10:00–11:00 一小时。通过显式入口预览保持 Vault 字节，确认后回读同一块 UUID。 |

## 联合候选接入与正式验收

1. 在正式任务 `task_14875a16b2e3` 的产品／Runtime 联合工作树吸收固定的代码提交。
   联合 HEAD 构建真实 CLI、Daemon 和 Worker，再跑本目录脚本及 `checks.tsv` 中的门禁。
   记录联合 SHA、命令、退出码、日志和合成 Vault 摘要。继续使用既有 Run DAG 进行正式验收。
2. Daemon/IPC 从已验证的当前 `Vault` 传给 Application 的 `availability_in_snapshot`、
   `work_schedule_in_snapshot` 和 `time_blocks_in_snapshot`，沿用明确的时区、查询限额以及现有帧和缓存失效规则。
   TUI 的本地路径复用这些函数，默认 Vault 走 IPC。读列表及选择键携带原生块 UUID
   和周期 `occurrence_key`，用真实 PTY 验证编辑、选择恢复和用户明确确认。
   对同一合成 Vault 对比 CLI、TUI/IPC、MCP 的规范化时段、标记和冲突。
3. MCP 可提交待审批的 `ScheduleDraft`，持久化 `ScheduleReview` 并绑定提案 revision 和用户批准。
   批准后统一调用 `VaultCommands::commit_approved_schedule`。Runtime 处理非阻塞锁争用、
   stale、冲突和不确定发布。对不确定发布按 UUID 和精确来源内容核对，已应用的提案返回原回执。
   CLI 当前用 `preview` 与显式 `confirm --yes` 走这一写入路径。
4. Case 2 使用 #65 的三层 WorkItem、`calibrate → analysis` 跨项目依赖及真实 Workflow 产物。
   通过公开入口实际记录 `analysis` 的 60 分钟 Focus，用 180 分钟估时减去 Focus 后分配
   `analysis` 09:00–10:00 和 11:00–12:00、`draft` 13:00–14:00，并报告 `replicate` 被阻塞。
   验证 45 分钟窗口无法放下 60 分钟最短块。用 TUI/CLI 审批和 MCP 入队测只读预览、两种锁次序、
   外部 Busy、基础 revision 漂移及发布前后故障。在同一 `analysis` UUID 上通过公开入口附加真实
   `report.create` Artifact Evidence，再重启验证依赖、两块、Focus、Evidence 和原文。
   通过固定时钟和进程重启检查原生 Focus 的 600 秒 checkpoint 与 `NeedsReview`。
5. Case 3 在相同合成输入上以真实 Runtime `0 8 * * *` 触发 Pending 提案。
   使用 `(workspace UUID, schedule UUID, 原计划本地日期)`，覆盖纽约春秋切换、`RunOnce` 补跑，
   以及持久化前和提案持久化后但消费标记尚未落盘的 crash。分别用独立副本验证拒绝与确认、
   审阅后插入 Busy、stale、重复 tick、进程重启和已应用回执重放。
   Runtime 负责持久化及消费，审批后的 Markdown 发布复用上述锁内路径。

## 固定代码与日志

2026-11-30 在 Linux AArch64 对 `d68e6074850bd7bd3c2878700c3e29c3809651ba`
完成验证。`cargo xtask check` 的格式、Clippy 和全工作区门禁退出 0，共 848 项测试通过。
示例 Vault 校验、真实 CLI 回放和 Linux sandbox smoke 均退出 0。
主分支历史中的 [`1d7a6d7`](https://github.com/MCB-SMART-BOY/mcbtodo/commit/1d7a6d79cb2fa9e4ebbfeba3885decd9f025a816) 与上述受测提交的源码及测试相同，差异仅在历史验收记录。

[命令与退出码](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase4-scheduling-product/checks.tsv)列出 11 项检查。[归档目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase4-scheduling-product/logs)保留其中 10 份日志，每份均记录受测提交、命令与退出码。`xtask-check` 的压缩日志未收入该目录。
