# 选一个起点

从用户看到的失败开始。先读一行对应的入口和相邻测试，只有跨边界时才加读下一行。`cargo xtask agent list` 显示工作流绑定的角色和技能。

同名命令、术语或历史结论看似能直接套用时，查[反直觉案例索引](counterexamples.md)，按条目回到对应手册和测试。

| 问题 | 工作流 | 上下文与能推翻结论的观察 |
| --- | --- | --- |
| 今天、过期、依赖、计划 | develop | [单根工作台](../../docs/workspace-desk.md)、[协作计划](../../docs/mcp-daily.md)、[历史 Markdown 批次](../../docs/done-batch.md)。预览后另一个客户端改动依赖 |
| 归属和重复计算 | architecture / architecture-evolution / ports | [产品蓝图](../../docs/blueprint-review.md)、[实现地图](../../docs/architecture.md)、[集成边界](../../docs/meros-integration.md)、[依赖检查](../../xtask/tests/dependency_boundary.rs)。改标题不改图，查询仍需刷新 |
| Vault 格式、Scope 语义、Schema 与提交协议评审 | vault-design | [正式标准](../../docs/vault-standard.md)、[工程架构](../../docs/vault-architecture.md)。互为成员的 Scope 拆库后，谁还能提交 |
| 监听、文件、SQLite、业务批次 | storage | [单根常驻服务](../../docs/workspace-resident.md)、[单根提交](../../docs/workspace-commit.md)、[捕获](../../docs/vault-capture.md)、[发布](../../docs/vault-plans.md)、[Markdown 演练](../../docs/vault-markdown.md)。丢事件或提交后丢回执 |
| 备份、恢复、交换与换机 | sync | [恢复](../../docs/migration.md)、[交换](../../docs/exchange.md)。第二次恢复后重发旧请求、旧审批或已执行事件 |
| Agent、MCP、Worker | agent | [入站 MCP](../../docs/mcp-daily.md)、[出站调用](../../docs/agent-adapter.md)、[执行](../../docs/workflows.md)。权限过期或动作后断连 |
| 客户端与系统能力 | tui / platform | [终端](../../docs/tui-daily.md)、[桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)、[配置](../../docs/settings.md)。重排后焦点或确认身份变化 |
| 性能与构建 | benchmark / engineering | [分段测量](../../docs/vault-stages.md)、[工程入口](../../xtask/src/main.rs)。更换构建目录、基线或数据分布 |
| 开发助手 | agent-maintenance | [注册表](../registry.toml)、[冷启动测试](../../xtask/tests/agents.rs)。错误的角色或缺失技能也被接受 |
| 评审、交付、资料 | review / audit / contribution / documentation / completion / release | [贡献](../../CONTRIBUTING.md)、[证据](../../docs/architecture-assessment.md)、[提案](../../docs/standards/README.md)。目标、实际行为和验收范围不一致 |
