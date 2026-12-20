# 设计与历史定位

这里保留当年迁移归档内的[重构方案与路线图](sources/roadmap.md)、[验收目标](sources/phase0-8-acceptance.md)和[阶段设想](sources/chief-roadmap.md)原文。它们记录当时的方向和假设，不能用作当前命令或完成声明。现在的用户换机流程见[迁移与恢复](../../docs/migration.md)。

2026 年 11 月的 Orca 交接清单、分支对应、复验、旧工具及历史任务可在[归档基线](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/.agents/migration)核对。分支退役后，在包含完整历史的检出中按提交查阅。

1. 打开[迁移清单](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/.agents/migration/refs.json)，用旧分支名或原提交号定位条目。公开快照用 `public_oid`，原始 `oid` 可能只存在于私有备份。
2. 例如，运行 `git show 6d6eb560c9d0ed452c7acf89479a18520a1a5198:evidence/workitem-migration-apply/report.md` 查阅 WorkItem 迁移验收。该快照已进入主线，当前复测见[工程手册](../../docs/engineering.md#重构期间必须保住的行为)。

2026 年 12 月复核了 26 个历史分支。67 个原提交在主线均有对应版本，逐次比较后仅有日志、原始样本和验收材料差异。7 个工作树中的变更另按文件复核，补回了迁移的命令行回归场景和缺失的实验条件。原始终端录制及本机日志保留在私有备份中。
