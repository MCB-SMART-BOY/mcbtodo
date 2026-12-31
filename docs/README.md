# mcbtodo 使用与开发手册

**第一次使用**，准备[程序和 jq](../distro/README.md#按平台安装)，从[核对字幕到全片试放](first-project.md)。先体会前置怎样阻止一次过早的完成，再用回执撤回决定。需要 AI 时再接入。**已有数据**，先看[版本和工作区配对](compatibility.md)，再看[本次变化与回退](release-0.12.6.md)。

## 从一个空目录学会一件事

| 想亲手验证 | 操作和结果 |
| --- | --- |
| 提前试放能否完成 | [从空库到第一次撤回](first-project.md)，核对原请求成功、当前已经撤回 |
| 在不同界面看同一个决定 | 在[同一演练库](first-project.md#换到终端或桌面)打开 [TUI](tui-daily.md#在影展中核对字幕) 或 [Desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#从桌面完成第一项工作)，比较日历和关系图 |
| 给工作分两段时间 | [在上一步的影展库里改期](workspace-segments.md)，只移除周四的时段，保留周二和截止日 |
| 让 Agent 起草，人复核 | [交给另一身份再收回权限](human-led-work.md)，另起临时库，核对草稿、采纳和完成的区别 |
| 让程序参与 | [MCP 影展练习](mcp-first-run.md)和 [Rust 客户端示例](../examples/sdk-daily/README.md)各用独立库，看宿主怎样读取和提交 |
| 管理跨项目的工作 | 用[源码示例](../examples/README.md)建独立 SQLite 库，核对一次批量完成的解锁和变化页 |

## 运行单根工作区

本节的工作、资料引用、计划和执行记录归一个 SQLite 根管理。工作说明可以用 Markdown 写。若你已有一组作为原始数据的 Markdown 文件，请转到[文件库](#markdown-路径的日常操作)。手机应用把自己的库保存在手机上，详见[安装和备份](release-0.12.6.md#android)。

| 当前任务 | 操作指南 |
| --- | --- |
| 每天从哪里开始 | [常驻服务和命令表](workspace-resident.md) · [CLI 排期与撤回](cli-review.md#在-sqlite-工作区安排一天) · [终端键位](tui-daily.md) · [设置](settings.md#单根工作区与桌面设置) |
| 选择服务和连接方式 | Linux 多进程用[用户服务](../deploy/systemd/README.md)。跨账号或跨设备按[会话和 TLS](scope-authorization.md#同机跨账号与跨设备)连接。Windows 和社区构建见[平台范围](architecture.md#平台验证范围) |
| 一起排期、比较草稿 | [工作台与日计划](workspace-desk.md) · [创建依赖图草稿](workspace-desk.md#从一份草稿创建依赖图) · [项目活动期](workspace-root.md#按日期找项目) · [范围目录与集合](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#工作环境和集合) |
| 让 AI 帮忙，控制本次交给它的内容 | [本机项目和受限连接](agent-programs.md) · [会话](scope-shell.md#本机对话和流式回复) · [资料页 Q 和来源授权](vault-sources.md) |
| 授权、派工和审核 | [账号与会话](scope-shell.md) · [成员授权](scope-shell.md#在桌面核对成员授权) · [指派和执行记录](workspace-root.md#指派与实际执行) · [MCP 单项工具](mcp-daily.md#allow-run) |

## Markdown 路径的日常操作

独立 Markdown 库与 SQLite 分开初始化，依赖各自的版本和恢复流程。用独立目录演练，避免两种服务争用同一个用户端点。

| 场景 | 操作指南 |
| --- | --- |
| 开始或继续 | [空库、截止日、解锁](daily-loop.md) · [跨日整理、重开与撤回](resume.md) · [路径、时区、主题与键位](settings.md#markdown-工作台偏好) |
| 一起安排一天 | [MCP 配置与权限](mcp-daily.md) → [看差异、部分采纳、提交与撤回](day-plans.md) |
| 找空闲、移动时间块和设置提醒 | [日历与可用时间](calendar.md) · [专注计时与日报](focus-reports.md) |
| 查看大纲和筛选 | [工作区与原生 WorkItem](workitems.md) · [查询、编辑和保存视图](workitem-query.md) |
| 脚本和工作流 | [输入与解锁管道](complete-pipelines.md) · [批次顺序和发布规则](done-batch.md) · [授权和调度](workflows.md) · [样本模拟](../examples/workflow/README.md) · [Agent 接入](agent-workflow-bridge.md) |

## 遇到问题时

- **写入后失联**。保留原始请求。SQLite 按[请求编号查回执](workspace-root.md#批量完成模拟丢失应答)或重新打开原计划。Markdown 核对[业务批次与恢复](vault-plans.md)。外部程序的执行效果见[执行记录](workflows.md)。查不到回执不能证明失败。
- **想撤回**。SQLite 先[预览提交](first-project.md#撤回一次完成)或[核对整份计划](workspace-desk.md#找回上一步)。Markdown 按[日常撤回](recovery-daily.md)或[计划撤回](day-plans.md)处理。
- **库或日期看起来不对**。依次查[实际选择和时区](settings.md)、[运行中的服务](../deploy/systemd/README.md)、[版本配对](compatibility.md)。看到意外的建库提示时停下核对原路径。
- **换机或升级**。先查[备份范围](storage-and-sync.md)，再做[试恢复和迁移](migration.md)。[离线交换和只读投影](exchange.md)只传递选中的信息。

## 查询接口和处理结果

[Cargo 包与职责](naming.md#cargo-packages) · [Rust SDK](client-sdk.md) · [客户端操作对照](sdk-consumers.md) · [MCP 工具与授权](mcp-daily.md) · [报错和回执](error-contract.md) · [投影样本](contracts/vectors/README.md) · [命令行请求](workspace-root.md)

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
| 已经验证到哪一步 | [架构验收](architecture-assessment.md) · [按场景查实测报告](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.6/evidence/README.md) · [原始长文与历史记录](archive/README.md) |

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

[设计书](design.md)定义产品目标。[设计检验清单](mcbtodo-design-principles.md)区分使用者、执行者与复核者。[统一蓝图](blueprint-review.md)、[工作区决策](workspace-decisions.md)与 [CLI 评估](cli-review.md)保留场景、取舍和候选方案。另见 [TUI 设计系统](tui-design.md)、[RBIC / MAS 草案](standards/README.md)与[参考材料来源](references/README.md)。使用安装包时以同版命令帮助和操作手册为准。

## 参与开发

离线阅读请从这份手册的相对链接进入。测试用例库、基准报告、历史验收数据、CI 和仓库协作规则链接到线上版本。运行完整检查时需要检出整个仓库，遵循所检出版本的 `.agents/` 规则与 `.github/` 配置。已下载 0.12.0 构建源码包的读者见[同版文档位置](../distro/README.md#release-source)。

[贡献指南](../CONTRIBUTING.md) · [包名与程序](naming.md) · [依赖维护](dependency-maintenance.md) · [许可](licensing.md) · [第三方通知](third-party-notices.md) · [安全报告](../SECURITY.md)

[CI](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.6/.github/workflows/ci.yml)执行测试，[发布准备](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.6/.github/workflows/release-preparation.yml)生成待核验材料。发行路径分为 [crates.io 和三平台归档](../distro/README.md)、[AUR](../distro/aur/README.md)与 [Nix 配方](../distro/nix/README.md)。

### 仓库协作流程

开发助手的[共享规则](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.6/.agents/instructions.md)、[说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.6/.agents/README.md)与[注册表](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.6/.agents/registry.toml)约束仓库工作。产品里的 Agent 使用上方的 MCP 与适配器指南。

从[开发助手目录](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.6/.agents/README.md)选择流程和技能，使用 `cargo xtask agent list` 查看当前路由。测试、基准与交付边界见[工程手册](engineering.md)。

同一条命令的完整示例放在对应操作指南。架构页负责解释实现，验收记录保留输入、环境与局限。新增指南时在这里按用户要做的事登记，并在对应版本实跑。

[返回项目首页](../README.md)

[两仓发布与中断恢复](ship.md)介绍 GitHub Actions 与 `cargo xtask ship`。

## 历史发行说明

按[旧版配对表](compatibility.md#历史组合)选择对应说明，仅用来识别保留的程序和原始副本。当前安装看[本次发行](release-0.12.6.md)。

[0.12.5 安装与更新](release-0.12.5.md) · [0.12.4 原生 Agent 与本机模型](release-0.12.4.md) · [0.12.3 会话分支与附件](release-0.12.3.md) · [0.12.2 共用本机模型服务](release-0.12.2.md) · [0.12.1 本机项目与安装](release-0.12.1.md) · [0.12.0 委派和 IPC 13](release-0.12.md) · [0.11.0 版本配对与旧库转换](release-0.11.md)

[0.10.1 团队交接与桌面升级](release-0.10.1.md) · [0.10.0 Scope 授权、TLS 与 IPC 9](release-0.10.md) · [0.9.1 传输、依赖与建库修复](release-0.9.1.md) · [0.9.0 并行执行与 IPC 5](release-0.9.0.md) · [0.8.0 核心独立升级与 IPC 4](release-0.8.0.md) · [0.7.5 跨平台桌面与版本配对](release-0.7.5.md) · [0.7.4 核心与 SDK 配对](release-0.7.4.md) · [0.7.3 投影重建与升级](release-0.7.3.md) · [0.7.2 依赖与回滚](release-0.7.2.md) · [0.7.1 依赖查询和投影](release-0.7.1.md) · [0.7.0 组合安装与旧版本切换](release-0.7.md)
