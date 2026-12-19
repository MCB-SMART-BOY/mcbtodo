# mcbtodo 工程入口

修改前读[共享规则](.agents/instructions.md)。按任务在[上下文索引](.agents/context/index.md)选一个工作流。`cargo xtask agent list` 列出工作流、角色和默认技能。

Vault 格式和 Scope 语义评审用 `cargo xtask agent prepare --harness generic --workflow vault-design`。只更新说明用 `documentation`。涉及现行库的写入恢复用 `storage`，备份与跨库交换用 `sync`。

- [工程工作流](.agents/README.md)指导开发助手。[产品 MCP](docs/mcp-daily.md)和[工作流 Agent](docs/agent-adapter.md)各有独立授权。
- [贡献说明](CONTRIBUTING.md)与[文档入口](docs/README.md)分别维护开发步骤和用户资料。并行或跨会话工作遵循[交接协议](.agents/protocols/collaboration.md)。
