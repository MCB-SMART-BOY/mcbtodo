# mcbtodo 使用与开发手册

先选一件要做的事。日常工作、计划、执行和复核都在同一个 SQLite 工作区。已有 Markdown 库的用户请看[独立入口](#markdown-路径的日常操作)。

| 现在要做什么 | 第一步 | 接下来 |
| --- | --- | --- |
| 开始使用或更新旧程序 | [版本与升级](release-0.12.md) | [电脑安装](../distro/README.md) · [Android](release-0.12.md#android) · [检查 Linux 服务](../deploy/systemd/README.md) |
| 把任务交出去，保留决定权 | [亲自演练委派和复核](human-led-work.md) | [指派和执行记录](workspace-root.md#指派与实际执行) · [单项 MCP](mcp-daily.md#allow-run) |
| 决定下一步，整理日历 | [终端](tui-daily.md) · [桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md) | [跨客户端排期](workspace-desk.md) · [命令行](workspace-resident.md) |
| 在本机项目里请 AI 协助 | [选项目和接收方](agent-programs.md) | [材料和范围](scope-shell.md) · [核实引用](vault-sources.md) |
| 和另一账号或设备协作 | [最小授权与 TLS](scope-authorization.md) | [签发、撤权和交接](scope-testing.md) |
| 命令断开或结果不确定 | [按请求编号查回执](workspace-root.md#批量完成模拟丢失应答) | [错误与处理](error-contract.md) · [备份、迁移与恢复](migration.md) |
| 开发客户端或修改核心 | [SDK 入门](client-sdk.md) · [各端差异](sdk-consumers.md) | [架构](architecture.md) · [工程验收](engineering.md) · [贡献指南](../CONTRIBUTING.md) |

Linux 常驻服务供多个已授权进程访问。macOS 和 Windows 的桌面窗口在同一个进程内共享私有连接。支持范围见[平台矩阵](architecture.md#平台验证范围)。[统一产品蓝图](blueprint-review.md)另列长期方向。

## 运行单根工作区

[给同一份工作安排多个时段](workspace-segments.md)介绍桌面分段拖动、开始提醒、撤回、CLI 和 SDK 接入。

按[示例](../examples/README.md)从空目录生成默认 Vault，再看[工作区请求、撤回和文档修订](workspace-root.md)与[常驻日常命令、游标和实测](workspace-resident.md)。单根 CLI、TUI、GUI 和 MCP 的共同入口见[今日工作台与各范围会话](workspace-desk.md)。[Scope Shell 操作手册](scope-shell.md)说明怎样为独立 User 签发会话、委托、切换输入程序和撤权。主体、接入方式和验收责任的区别见[设计检验清单](mcbtodo-design-principles.md)。桌面支持[范围目录与集合](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#工作环境和集合)、[本机多会话](scope-shell.md#本机对话和流式回复)、[新建依赖图草稿](workspace-desk.md#从一份草稿创建依赖图)、[项目活动期](workspace-root.md#按日期找项目)和[单根离线换机](migration.md)。0.3.1 的 SQLite 工作区请先按升级说明转换到新目录。

## Markdown 路径的日常操作

| 场景 | 从这里开始 |
| --- | --- |
| 收集想法、添加依赖、设置截止日和时间块 | [从空库到第一次解锁](daily-loop.md) · [可运行的示例库](../examples/README.md) |
| 过了一晚，昨天的工作怎么办 | [跨日整理、调整依赖、重开与撤回](resume.md) |
| 人和 Agent 一起排一天 | [MCP 配置与权限](mcp-daily.md) → [看差异、调整、部分采纳、提交与撤回](day-plans.md) |
| 接入本机 Agent 或编写自己的程序 | [终端、ACP、CLI 与配置](agent-programs.md) · [一个程序接入工作台和工作流](agent-workflow-bridge.md) |
| 管理 OpenCode、Codex、服务与权限 | [桌面设置](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#打开桌面设置) · [成员授权](scope-shell.md#在桌面核对成员授权) · [本机限制](scope-shell.md#限制本机-agent) |
| 换成终端或桌面操作 | [TUI](tui-daily.md) · [Linux 桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md) · [路径、时区、主题与键位](settings.md) |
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

使用 Rust 客户端接入运行中的单根工作区，见 [SDK 入门、写入结果与迁移](client-sdk.md) 和 [独立消费示例](../examples/sdk-daily/src/main.rs)。各端的调用边界与功能入口见 [SDK 操作对照表](sdk-consumers.md)。

| 从一个问题出发 | 追踪路径 |
| --- | --- |
| 单根提交怎样抵达各个读者 | [Meros Runtime 持有工作区](workspace-resident.md) → [SQLite 决议](workspace-commit.md) |
| 哪些客户端走同一条业务路径 | [架构和平台矩阵](architecture.md) → [Daemon 提交与查询合并](daemon-submission.md) → [多视图复用](vault-views.md) |
| 修改 Markdown 后怎样发现变化 | [开放编辑、监听和缓存](vault-capture.md) → [各阶段测量](vault-stages.md) → [写入批次](vault-plans.md) → [业务提交与恢复](vault-commit.md) |
| 直接关系、图服务和持久化分别归谁 | [Meros 接入](meros-integration.md) → [Runtime 分区与提交](meros-runtime.md) → [存储与同步](storage-and-sync.md) |
| 写适配器或外部工具需要什么 | [Agent 适配器](agent-adapter.md) · [现有只读投影契约](contracts/mcbtodo-projection-v1.md) |
| Android 工作台如何验收 | [GPUI 全新安装、离线写入、中文输入和同版备份恢复](android-device.md) |
| 已经验证到哪一步 | [架构验收](architecture-assessment.md) · [按场景查实测报告](../evidence/README.md) · [原始长文与历史记录](archive/README.md) |

## Vault 与 Scope

| 需要判断什么 | 看哪一份 |
|---|---|
| 已定的格式、归属、成员、文档、拆分和协作 | [Vault 与 Scope 标准 A–F](vault-standard.md) |
| 在新库建 Scope、共享文档、批量完成、重试和撤回 | [单根操作手册](workspace-root.md) · [提交与恢复实测](workspace-commit.md) |
| 谁能操作某个范围，怎样复验退组和重试 | [授权规则](scope-authorization.md) · [Scope 验收](scope-testing.md) · [十机发布团队](scope-testing.md#十机发布团队) |
| 数据库表、提交、crate 分工、Meros 边界及一次性转换 | [工程架构与验收条件](vault-architecture.md) |
| 既有存储选择的证据与缺口 | [Markdown 提交](vault-commit.md) → [SQLite 与追加日志实验](vault-authority.md) |
| 目前怎样读库、备份、转换 | [存储手册](storage-and-sync.md) · [Markdown 布局及演练](vault-markdown.md) · [迁移操作](migration.md) |

## 产品方向与设计原文

[设计书](design.md)定义产品目标。[统一蓝图](blueprint-review.md)、[工作区决策](workspace-decisions.md)与 [CLI 评估](cli-review.md)保留场景、取舍和候选方案。另见 [TUI 设计系统](tui-design.md)、[RBIC / MAS 草案](standards/README.md)与[参考材料来源](references/README.md)。使用安装包时以同版命令帮助和操作手册为准。

## 参与开发

[贡献指南](../CONTRIBUTING.md) · [包名与程序](naming.md) · [依赖维护](dependency-maintenance.md) · [许可](licensing.md) · [第三方通知](third-party-notices.md) · [安全报告](../SECURITY.md)

[CI](../.github/workflows/ci.yml)执行测试，[发布准备](../.github/workflows/release-preparation.yml)生成待核验材料。发行路径分为 [crates.io 和三平台归档](../distro/README.md)、[AUR](../distro/aur/README.md)与 [Nix 配方](../distro/nix/README.md)。

### 仓库协作流程

开发助手的[共享规则](../.agents/instructions.md)、[说明](../.agents/README.md)与[注册表](../.agents/registry.toml)约束仓库工作。产品里的 Agent 使用上方的 MCP 与适配器指南。

从[开发助手目录](../.agents/README.md)选择流程和技能，使用 `cargo xtask agent list` 查看当前路由。测试、基准与交付边界见[工程手册](engineering.md)。

同一条命令的完整示例放在对应操作指南。架构页负责解释实现，验收记录保留输入、环境与局限。新增指南时在这里按用户要做的事登记，并在对应版本实跑。

[返回项目首页](../README.md)

## 历史发行说明

[0.11.0 版本配对与旧库转换](release-0.11.md)

[0.10.1 团队交接与桌面升级](release-0.10.1.md) · [0.10.0 Scope 授权、TLS 与 IPC 9](release-0.10.md) · [0.9.1 传输、依赖与建库修复](release-0.9.1.md) · [0.9.0 并行执行与 IPC 5](release-0.9.0.md) · [0.8.0 核心独立升级与 IPC 4](release-0.8.0.md) · [0.7.5 跨平台桌面与版本配对](release-0.7.5.md) · [0.7.4 核心与 SDK 配对](release-0.7.4.md) · [0.7.3 投影重建与升级](release-0.7.3.md) · [0.7.2 依赖与回滚](release-0.7.2.md) · [0.7.1 依赖查询和投影](release-0.7.1.md) · [0.7.0 组合安装与旧版本切换](release-0.7.md)
