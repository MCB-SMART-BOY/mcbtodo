# 按场景查验收记录

当前验收请用[工程手册](../docs/engineering.md)。旧驱动、生成数据和原始日志按[固定提交](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence)回查。

当前支持请查[平台和工作区](../docs/architecture.md#平台验证范围)及[配套版本](../docs/compatibility.md)。[0.2.3 的架构验收](../docs/architecture-assessment.md)记录了早期版本的边界。这里按问题查找当时的环境、输入、断言和限制。旧报告里的命令、提交与性能数据只对应报告所用版本。部分体积较大的原始日志没有随仓库发布，报告中保留原始路径便于追溯。

## 使用场景

- 跨账号与跨设备授权可看[十机 Scope 协作](scope-cluster/report.md)。
- 规划一天可看[个人日程](daily-planning-case3/report.md)、[研究项目](research-project-case2/report.md)及[联合候选记录](research-project-case2/joint-candidate.md)。
- 图与文档可看[原生依赖](native-workitem-dependencies/report.md)、[搜索及编辑](workitem-edit-search/report.md)、[保存视图](workitem-saved-views/report.md)、[批量移动和中断恢复](workitem-batch-move-recovery/report.md)。
- 换库前可看[预演](workitem-migration-preview/report.md)、[正式迁移](workitem-migration-apply/report.md)、[离线交换](phase8-logical-sync/report.md)、[Linux 安装](phase8-linux-install/report.md)。
- 自动化可看[提案审批](proposal-application/REPORT.md)、[执行环境](runtime-application-phase1/REPORT.md)与[工作流](workflow-application/REPORT.md)。

## 历史阶段

| 范围 | 记录 |
| --- | --- |
| 第二阶段 | [联合验收](phase2-joint-acceptance/report.md) |
| 终端布局与命令 | [面板](phase3-pane-workspace/report.md) · [日历](phase3-calendar-panes/report.md) · [命令注册](phase3-command-registry/report.md) · [模态键位](phase3-modal-keymap/report.md) · [联合验收](phase3-joint-acceptance/report.md) |
| 时间管理 | [先决条件](phase4-time-management-preflight/report.md) · [排程](phase4-scheduling-product/report.md) |
| 工作流节点 | [场景输入](phase5-case4-fixture/report.md) · [类型化查询](phase5-workflow-typed-query/report.md) · [节点验证](phase5-node-acceptance/report.md) · [联合候选](phase5-node-acceptance/joint-candidate.md) |
| 事件与资源 | [基线](phase6-event-resource-baseline/REPORT.md) · [验收范围](phase6-event-resource-baseline/ACCEPTANCE.md) · [后续场景](phase7-case5-fixture/report.md) |

## 性能实验

[月历](../benchmarks/calendar-month/REPORT.md) · [终端延迟](../benchmarks/tui-latency/REPORT.md) · [原生工作项](../benchmarks/native-workitems/README.md) · [查询](../benchmarks/workitem-query/README.md) · [架构原始长文](../docs/archive/README.md)

[返回文档目录](../docs/README.md)
