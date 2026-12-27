# 核对提交结果与计划变更

开发版核心 0.12.0、SDK 和 Desktop 0.13.0 使用 IPC 13。两端的 `workspace_contract` 必须是 `segments-v2.plan-set-v2.vault-v1.errors-v1`。旧版协议和旧计划凭据不能混用。构建方式见[开发指南](../CONTRIBUTING.md)。测试用新建的临时工作区，保留现有工作区及配套程序。

## 写入之后该做什么

| 收到的证据 | 客户端动作 |
| --- | --- |
| `not_sent` | 请求没有发出。检查连接、配置或本地输入，保留用户的草稿。 |
| `rejected` | 服务已明确拒绝。按原因修正，涉及版本和计划的决定先重新核对。 |
| `unknown` | 本次写入可能已经生效。暂停依赖它的操作。只查询原请求、计划或审计记录。 |
| `read_failed` | 读取未完成。保留之前的写入状态，重新核对身份和可见范围。 |
| 成功回执 | 显示已经保存。刷新或清理失败单独处理，勿再次提交。 |

SQLite 丢失写入应答时，在原工作区、身份、会话和作用域下运行 `mcbtodo workspace receipt 请求UUID`。需要显式选择作用域时，在 `workspace` 前加 `--scope 作用域UUID`。查不到可见回执仍可能有请求在途，不能推断写入失败。计划用 `mcbtodo plan show 计划UUID` 核对，新草稿没有可用编号时用 `mcbtodo plan list`。用户、团队与授权变更需要核对管理记录及审计。CLI 遇到结果未知的日常写入返回 7，诊断写到标准错误。

[SDK](client-sdk.md) 的工作区调用保留 `WorkspaceError`，可从返回的错误下转取得。先读 `phase`，再读 `code` 和 `reason`。仅 `recovery()` 说明结果未知时如何核对。原始请求决定操作、作用域及核对编号。丢失应答、错误目标、错认回执都不能授权重发。服务主机的异常链、文件名、票据和请求正文不会进入工作区失败帧。参见 [MCP 工具失败](mcp-daily.md) 和[协议实现](../crates/protocol/src/workspace/outcome.rs)。

## 计划与日常视图

`stale_plan_proof` 表示所审阅的事实已变化，`stale_version` 表示版本条件不符。日常 CLI 返回 4，应用或撤销计划前应重新查看差异。`plan_decided` 是已经决定的计划，`plan_blocked` 表示仍有阻断项，这两种明确拒绝返回 1。

`issues` 每项给出 `reason` 和可选的一基 `row`。未知原因仍阻止提交。建议性 `conflicts` 中的 `work` 和 `row` 定位当前计划的工作，`hidden` 表示遮蔽，`detail` 仅供显示。不要从文案提取工作编号、行号或权限。证明绑定有序编辑、选择、阻断原因和相关版本、依赖或时段等事实，界面翻译不参与决定。

Markdown 单项完成、批量完成及编辑的成功回执可带 `projection_warning`。收到 `pending`、`refresh_failed`、`invalid_graph` 或 `store_unavailable` 时保留已确认回执，先读取已保存内容再刷新。Vault 本地诊断可检查环路中的工作和原始原因，权限受限的工作区失败回复不传递这些诊断。
