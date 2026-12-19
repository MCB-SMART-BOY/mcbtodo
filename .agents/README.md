# mcbtodo 开发助手目录

从[共享规则](instructions.md)和[上下文索引](context/index.md)定位任务。这里只管理参与仓库开发的客户端。产品里的 Agent 调用和 MCP 工具分别见[适配器](../docs/agent-adapter.md)与[日常 MCP](../docs/mcp-daily.md)。

```sh
cargo xtask agent list
cargo xtask agent prepare --harness generic --workflow review
cargo xtask agent prepare --harness generic --workflow vault-design
cargo xtask agent prepare --workflow storage --skill mcbtodo-benchmark
cargo xtask agent validate
cargo test --locked -p mcbtodo-xtask --test agents
```

[注册表](registry.toml)维护默认路由。`prepare` 只读取本地文件，按顺序拼接根入口、共享规则、一个客户端、一个角色、一个工作流与所需技能。`--skill` 可重复，按首次出现去重。输出为私有缓存 `~/.mcbtodo/cache/agents/context/` 中的文件路径，缓存按内容摘要命名，任务正文不写入。`list` 和 `validate` 不写缓存。历史记录、产品数据和其他流程不进入提示。

`run` 才会向已安装客户端传入上下文与任务。例如授权使用本机客户端后，可执行 `cargo xtask agent run --harness codex --workflow review '检查本次改动是否重复写入完成事件'`。客户端自行处理网络与权限。过长的上下文改传文件路径。仓库文档、角色和任务记录不会授予系统权限。执行前确认当前检出与客户端可信。

## 客户端与职责

- 客户端按显式 `--harness`、`MCBTODO_HARNESS`、会话、PATH 选择。自动启动时跳过缺少程序的客户端。支持 [`codex`](harness/codex.md)、[`claude`](harness/claude.md)、[`opencode`](harness/opencode.md)、[`pi`](harness/pi.md)。[`generic`](harness/generic.md) 仅用于 `prepare`，用它执行 `run` 会报错。
- 工作流按 `--workflow`、`MCBTODO_WORKFLOW`、注册表默认值选择。角色由工作流指定。[`implementer`](roles/implementer.md)负责实现，[`reviewer`](roles/reviewer.md)只读分析，[`coordinator`](roles/coordinator.md)协调并行、集成与[交接](protocols/collaboration.md)。

## 按需技能

| 技能 | 何时加载 |
| --- | --- |
| [`mcbtodo-regression`](skills/mcbtodo-regression/SKILL.md) | 回归输入、独立预期、重启与旧视图 |
| [`mcbtodo-benchmark`](skills/mcbtodo-benchmark/SKILL.md) | 计时边界、对照、工作量与退出条件 |
| [`mcbtodo-refactor`](skills/mcbtodo-refactor/SKILL.md) | 依赖方向、唯一裁决、淘汰重复路径 |
| [`mcbtodo-engineering`](skills/mcbtodo-engineering/SKILL.md) | xtask、特性组合、实际产物和执行环境 |
| [`mcbtodo-workflow`](skills/mcbtodo-workflow/SKILL.md) | 执行、权限、取消与结果不明 |
| [`mcbtodo-vault`](skills/mcbtodo-vault/SKILL.md) | Scope 归属、文档修订、跨库引用与权威切换反例 |

## 工作流

| 场景 | 工作流 |
| --- | --- |
| 日常开发 | [`develop`](workflows/develop.md) · [`review`](workflows/review.md) · [`contribution`](workflows/contribution.md) |
| 架构与改造 | [`architecture`](workflows/architecture.md) · [`architecture-evolution`](workflows/architecture-evolution.md) · [`ports`](workflows/ports.md) |
| Vault 格式与 Scope 语义评审 | [`vault-design`](workflows/vault-design.md) |
| 数据与执行 | [`storage`](workflows/storage.md) · [`sync`](workflows/sync.md) · [`agent`](workflows/agent.md) |
| 前台与平台 | [`tui`](workflows/tui.md) · [`platform`](workflows/platform.md) |
| 工程 | [`engineering`](workflows/engineering.md) · [`benchmark`](workflows/benchmark.md) · [`agent-maintenance`](workflows/agent-maintenance.md) |
| 验收 | [`documentation`](workflows/documentation.md) · [`audit`](workflows/audit.md) · [`completion`](workflows/completion.md) · [`release`](workflows/release.md) |

维护时运行 `agent validate` 核对注册表、目录覆盖、路由、技能元数据及本页登记。集成测试从空环境枚举真实组合，并故意破坏配置来验证拒绝路径。产品目标与历史候选保存在[设计资料](migration/README.md)，当前换机操作见[恢复指南](../docs/migration.md)。
