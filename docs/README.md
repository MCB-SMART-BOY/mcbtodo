# mcbtodo 使用与开发手册

[安装程序](../distro/README.md) → [启动服务](../deploy/systemd/README.md) → [创建并完成第一项工作](../README.md#开始使用)。已有数据时先看[升级注意事项](release-0.2.md)。

## 今天要做什么

| 场景 | 从这里开始 |
| --- | --- |
| 收集想法、添加依赖、设置截止日和时间块 | [从空库到第一次解锁](daily-loop.md) · [可运行的示例库](../examples/README.md) |
| 过了一晚，昨天的工作怎么办 | [跨日整理、调整依赖、重开与撤回](resume.md) |
| 人和 Agent 一起排一天 | [MCP 配置与权限](mcp-daily.md) → [看差异、调整、部分采纳、提交与撤回](day-plans.md) |
| 换成终端或桌面操作 | [TUI](tui-daily.md) · [GUI 源码预览](gui-daily.md) · [路径、时区、主题与键位](settings.md) |
| 找空闲、移动时间块、重复任务和提醒 | [日历与可用时间](calendar.md) · [专注计时与日报](focus-reports.md) |
| 查看大纲、依赖、工作项和常用筛选 | [工作区与原生 WorkItem](workitems.md) · [查询、编辑和保存视图](workitem-query.md) |
| 脚本一次处理多件事 | [标准输入与解锁管道](complete-pipelines.md) · [批次顺序和发布规则](done-batch.md) |
| 让脚本在服务里运行 | [验证、发布、授权和调度](workflows.md) · [工作流示例](../examples/workflow/README.md) |

## 遇到问题时

- **刚做错一步**。先看[日常撤回和异常恢复](recovery-daily.md)。一次计划决定用[整批撤回](day-plans.md)，文件迁移用[迁移事务](migration.md)。
- **今天的日期或内容不对**。先查[时区与默认库](settings.md)，再查[服务是否同版](../deploy/systemd/README.md)。外部编辑后可在 TUI 用 `:reload`。
- **换机器或升级格式**。先查[备份包含哪些数据](storage-and-sync.md)，再做[备份、试恢复和迁移](migration.md)。[离线交换和只读投影](exchange.md)只传递选中的信息。
- **程序已经写入，客户端没收到结果**。先保留现场，按[业务批次与恢复](vault-plans.md)核对，避免重复提交。工作流的外部效果另看[执行回执](workflows.md)。

## 理解当前实现

| 从一个问题出发 | 追踪路径 |
| --- | --- |
| 哪些客户端走同一条业务路径 | [架构和平台矩阵](architecture.md) → [Daemon 提交与查询合并](daemon-submission.md) → [多视图复用](vault-views.md) |
| 修改 Markdown 后怎样发现变化 | [开放编辑、监听和缓存](vault-capture.md) → [各阶段测量](vault-stages.md) → [写入批次](vault-plans.md) |
| 直接关系、图服务和持久化分别归谁 | [Meros 接入](meros-integration.md) → [Runtime 分区与提交](meros-runtime.md) → [存储与同步](storage-and-sync.md) |
| 写适配器或外部工具需要什么 | [Agent 适配器](agent-adapter.md) · [只读投影 v1 契约](contracts/mcbtodo-projection-v1.md) |
| 已经验证到哪一步 | [架构验收](architecture-assessment.md) · [按场景查实测报告](../evidence/README.md) · [原始长文与历史记录](archive/README.md) |

## 产品方向与设计原文

[设计书](design.md)定义产品目标。[蓝图评估](blueprint-review.md)、[工作区决策](workspace-decisions.md)与 [CLI 评估](cli-review.md)保留场景、取舍和候选方案。设计细节见 [TUI 设计系统](tui-design.md)、[Vault 标准重规划](vault-standard.md)和 [RBIC / MAS 标准草案](standards/README.md)，另见[参考材料来源](references/README.md)。Vault 标准中“正式切换前”的说明保留了演练当时的边界。0.2.3 已可[审阅后按 UUID 迁移](migration.md)，全库根布局切换与投影 v2 仍各有独立目标。使用已安装版本时优先查询同版命令帮助和上面的操作手册。

## 参与开发

[贡献指南](../CONTRIBUTING.md) · [包名与程序](naming.md) · [依赖维护](dependency-maintenance.md) · [许可](licensing.md) · [第三方通知](third-party-notices.md) · [安全报告](../SECURITY.md)

[CI](../.github/workflows/ci.yml)执行测试，[发布准备](../.github/workflows/release-preparation.yml)生成待核验材料。发行路径分为 [crates.io 和 Linux 归档](../distro/README.md)、[AUR](../distro/aur/README.md)与 [Nix 配方](../distro/nix/README.md)。

### 仓库协作流程

开发助手的[共享规则](../.agents/instructions.md)、[说明](../.agents/README.md)与[注册表](../.agents/registry.toml)约束仓库工作。产品里的 Agent 使用上方的 MCP 与适配器指南。

| 任务 | 工作流 |
| --- | --- |
| 开发与接收贡献 | [`develop`](../.agents/workflows/develop.md) · [`contribution`](../.agents/workflows/contribution.md) · [`review`](../.agents/workflows/review.md) |
| 文档、审计与交付 | [`documentation`](../.agents/workflows/documentation.md) · [`audit`](../.agents/workflows/audit.md) · [`completion`](../.agents/workflows/completion.md) · [`release`](../.agents/workflows/release.md) |
| 架构与边界 | [`architecture`](../.agents/workflows/architecture.md) · [`architecture-evolution`](../.agents/workflows/architecture-evolution.md) · [`ports`](../.agents/workflows/ports.md) |
| 数据与同步 | [`storage`](../.agents/workflows/storage.md) · [`sync`](../.agents/workflows/sync.md) |
| 客户端与适配器 | [`agent`](../.agents/workflows/agent.md) · [`platform`](../.agents/workflows/platform.md) · [`tui`](../.agents/workflows/tui.md) |

同一条命令的完整示例放在对应操作指南。架构页负责解释实现，验收记录保留输入、环境与局限。新增指南时在这里按用户要做的事登记，并在对应版本实跑。

[返回项目首页](../README.md)
