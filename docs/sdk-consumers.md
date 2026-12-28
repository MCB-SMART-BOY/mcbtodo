# 各端怎样调用 mcbtodo-client

写新客户端时，先看[默认 SDK 的连接、提交和恢复](client-sdk.md)。以下各端需要更多信息，例如终端要输出完整回执，桌面要对照原计划逐行展示修改。它们按需启用适配器。核心程序仍负责运行服务和 Worker，单根存储的事务、权限与沙箱规则继续由核心执行。

桌面使用 `Arc<Desk>` 持有当前观察，通过 `poll_snapshot` 刷新。界面操作取结构化反馈，资源和范围使用 `ResourceEdit`。键盘和按钮不依赖命令标签长度。

## 操作与调用方

| 操作 | 调用方 | SDK 入口 | 必须保持的行为 |
|---|---|---|---|
| 连接服务、选范围、验证身份 | CLI、MCP、Shell、TUI、GUI | [Workspace 与 ToolSession](../crates/client/src/workspace.rs)、[Client 与 Session](../crates/client/src/session.rs)、Desk | 绑定根、世代和身份。每次操作由服务重新鉴权。已发出的写入不能因断线改走本地 |
| 看板、日期、依赖、按输入顺序解析工作 | CLI、MCP、Shell、TUI、GUI | Workspace 的 query、board、resolve 和 [Session 的工作台投影](../crates/client/src/interactive.rs) | 日期和时区与请求一致。窗口独立消费增量。CLI 保持 JSON、文本和标准输入输出 |
| 周视图和多段排期 | CLI、TUI、GUI、SDK | [Session::week](../crates/client/src/view.rs)、Desk::my_week | 一项工作只显示一行。逐段核对原起止时间，改动整组时使用同一份审阅依据 |
| 跨库引用和资料取用 | SDK、GUI | [Vault 与资源](../crates/client/src/vault.rs)、[引用](../crates/client/src/vault/citation.rs) | 工作区权限决定能看见哪些边，目标服务单独决定当次能否读取内容。禁止用同名来源代替其他世代或账号 |
| 新增、标题、到期日、时间块、依赖、完成、重开、批量、撤销 | CLI、MCP、Shell、TUI、GUI 各自原有的子集 | Workspace 的 daily、work、apply、receipt，[DeskAction](../crates/client/src/desk/operations.rs)，[Desk 的写入与恢复](../crates/client/src/desk/writes.rs) | 识别原请求和回执。保留预览、确认和冲突处理。刷新失败不会重新提交 |
| 草案、逐行调整、审阅、决定、撤回 | CLI、MCP、Shell、TUI、GUI、Agent 起草 | [Workspace::plan](../crates/client/src/workspace/plans.rs)，DeskAction 的 Review、Toggle、Set、Confirm 等，[批量排期](../crates/client/src/desk/batch.rs) | 核对计划 ID 和返回状态。依据审阅当时的证明提交。模型建议只能按权限起草 |
| 资源版本、范围目录、关系和手账 | CLI、工作台及原有只读调用方 | Workspace 的 resource 和 read，[Desk 的环境与管理编辑](../crates/client/src/desk/environment.rs)、[手账](../crates/client/src/desk/journal.rs) | 保留编辑时游标，受限票据只读取可见范围中允许的笔记版本 |
| 用户、会话、授权、撤权、审计 | CLI、Shell、GUI 及工作台身份查询 | [Workspace 的管理操作](../crates/client/src/workspace/access.rs)、[授权快照与确认](../crates/client/src/grants.rs) | GUI 用观察到的授权集合和原游标确认。私有票据文件不可覆盖，设备选项不能增加权限 |
| 全局历史、当前快照、变化通知 | CLI、获准的 MCP 工具、外部 SDK 使用者 | Workspace 的 show 和 changes，[Session::changes](../crates/client/src/changes.rs) | 分页必须连续，消费后才推进游标。默认 SDK 只返回失效信息，工作区快照和历史页只返回公开会话信息，均不含 `verifier` |
| 本机模型、工具审批、取消、恢复、聊天记录 | Shell、TUI、GUI | [AgentSelection 与 DeskAction::Ask](../crates/client/src/desk/operations.rs)、[审批](../crates/client/src/desk/agent/control.rs)、[会话](../crates/client/src/desk/conversations.rs) | 明确决定是否附带工作。审批绑定本轮对话和身份，批准后重新核对设备策略、游标和授权。取消后隐藏旧流式内容 |
| 外观、侧栏、分层偏好、快捷键、Agent 策略 | GUI、TUI 和终端启动 | [Preference](../crates/client/src/preferences.rs)、[terminal](../crates/client/src/preferences/terminal.rs) | 窗口维护设备偏好键名和展示状态。SDK 负责版本比较和原子写入。保存时核对已读版本，避免覆盖另一个编辑者。用户偏好以根和用户为键，更窄的层级还区分世代 |
| Markdown 日历、完成、提醒、专注、工作流 | CLI、MCP、TUI、GUI 各自原有的子集 | [daemon_client](../crates/client/src/daemon_client.rs)、[markdown](../crates/client/src/daemon_client/markdown.rs)、[runtime](../crates/client/src/daemon_client/runtime.rs) | 保留原服务的资源限制、分页与回执。异步视图使用 ViewRequest 并按缓存基线应用 |
| 本地 Markdown 查询与写入 | CLI、TUI、获准的 MCP 只读工具 | [LocalMarkdown](../crates/local/src/markdown_local.rs)、proposal、saved_views | 核心使用独立的 `mcbtodo-local`，保留修订检查和发布结果。GUI 不启用 |
| Markdown 完成事件、逻辑同步、投影、工作项迁移与离线日志升级 | CLI | `LocalMarkdown` 的具名方法 | CLI 解析参数、控制输入输出流和退出码。核心适配器负责打开所选库和校验修订。执行和恢复工作项迁移时按设备、提案和 Vault 的次序加锁，检查专注记录、绑定和证据 |

## 操作来源

| 服务看到的来源 | 发起入口 |
|---|---|
| `sdk` | Desktop、默认 SDK 会话 |
| `shell` | Shell、工作区 TUI |
| `cli` | CLI，含独占本地执行 |
| `mcp` | MCP 工具 |
| `agent:{适配器名称}` | 用户批准后由内置 Agent 创建的计划草稿 |

新增、编辑、完成、撤回和资源管理都沿用发起会话的来源。人工修订、采纳或撤回代理草稿时记录实际执行者的入口。来源参与回执核对，授权仍取决于用户、票据和范围。

## 如何确认提交结果

日常操作、工作事务和管理编辑共用[回执核验](../crates/client/src/outcome.rs)。核对原请求 ID、根、世代、用户、会话、Scope 和输入来源。产生提交时，序号只比原请求基线增加一。无净变化时，完整游标必须与基线一致。历史重试以原请求为准，允许服务已有更新的提交。预览只接受对应请求的审阅结果。

不匹配的写入回执意味着结果未知。保留原请求号并查询，禁止自动重发。具名用户能用同一票据执行 `mcbtodo workspace receipt 请求ID` 核对自己的 MCP 回执。此时输入来源可不同，用户、会话和范围仍须一致。管理凭据可在所选 Scope 内审计其他用户的回执，省略范围才查询整个工作区。审计不能代替原用户撤回。

`Work`、`Daily` 和 `Apply` 共用持久请求身份。重交仍需当前写权限，同一用户、会话和范围下的原请求可找回首次决定，即使工作已移走或撤回。已受理的无变化批次保留原回执，显式预览仍只返回审阅结果。新撤回要求原用户与操作范围匹配，普通票据还须与原会话一致。只剩读取权限时可以查自己的回执，不能重交写入。

## 各端还负责什么

- CLI 解析参数、选择根、渲染结果。建库、选择、备份、单根升级、修复和服务生命周期保留在宿主。允许离线操作时，CLI 提供[本地独占执行器](../apps/mcbtodo/src/workspace_cli/local.rs)。SDK 仅在首次探测确认没有监听者时选用。具名票据和要求在线的请求没有这个分支。所有准备请求（含所有者的 `workspace apply`）都先只读核对身份，只发送一次写入。已接入服务后即使连接中断，也不会改走本地执行。
- MCP 继续处理 JSON-RPC、工具目录、可见性、参数上限和结果大小。单根工具会话先核对读权限，始终使用原服务身份。工具不能通过参数扩大启动时给定的权限。
- Shell 处理行输入、终端和管道交互。TUI 和 GUI 管理焦点、表单、窗口和异步任务。控件调用 Desk::execute，需写入会话历史时调用 Desk::execute_recorded。命令输入框使用 send、send_line 或 send_ephemeral。显示标签不用于重新解析控件动作。
- native-agent 处理可选的模型进程和专用消息格式。工具授权只使用一次。等待回复的窗口要先结束或取消该轮，再切换范围和聊天。另开的独立窗口可继续操作。
- 0.7.0 删除了通用 exchange、workflow、fetch_views 和 fetch_views_cancellable。Markdown 使用 daemon_client::markdown 和 runtime 的具名操作，视图通过 view_request 和 fetch_view_update 读取。

## 如何复核

在 Linux 完整检出的核心仓库根目录按需选择。以下只为临时样本隔离子进程，单独运行也请用[独立开发终端](engineering.md#从故障选入口)。先跑 SDK 测试，改动跨层时再按[工程检查](engineering.md)选择 `cargo +stable xtask quick`、`verify` 或 `ci`。针对某一端可单独跑对应的 `smoke`。省略 `--bin-dir` 时，xtask 会构建本机程序并从 Cargo 取得实际路径，无需猜测 `CARGO_TARGET_DIR`。每一组使用临时工作区。

```bash
(
  set -e
  unset MCB_SESSION MCB_VAULT
  export TMPDIR=/tmp
  cargo +stable test --locked -p mcbtodo-client --all-features
  for check in daily shell mcp tui sdk; do
    cargo +stable xtask smoke "$check"
  done
)
```

某一组失败时循环立即停止。单独重跑对应组，例如 `cargo +stable xtask smoke sdk`，检查退出状态和该组断言。要指定已构建的程序，用 `cargo +stable xtask smoke --bin-dir "$bin" sdk`，其中 `bin` 是已核对的程序目录。

有本机 Codex 与 OpenCode 时，可另跑 `cargo +stable xtask smoke native`，模型应答来自临时回环服务。图形演练另需 Linux、Xvfb 和图形依赖。[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)通过 `MCB_RUNTIME_DIR` 指定发行核心所在目录。可通过 `MCB_TEST_DESKTOP_BINARY` 指定桌面发行程序，原生模型演练另用 `native_models`。版本核对和升级见[安装与发行](../distro/README.md)。
