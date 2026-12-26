# 用 Rust SDK 接入单根工作区

> SDK 0.12.0 与核心 0.11.0 要求 [IPC 12](release-0.11.md) 和 `workspace_contract = segments-v2.plan-set-v1.vault-v1`。IPC 9、10 及两种 IPC 11 预览均不能混用。替换或撤排一段工作时须提供原起止时间，见 [SDK 说明](../crates/client/README.md)。

`mcbtodo-client` 默认提供 Linux 本机单根工作区的阻塞式 Rust API。它只连接正在运行的服务，读取身份和可见数据，通过服务提交或核对变更。默认不启动后台进程、不打开 SQLite、不读取模型配置，也不要求异步运行时。耗时调用应放在界面的后台任务里。

自建客户端需要重新编译。用 `Grant::subject()` 和 `GrantReview::subject()` 区分个人与团队授权，单独处理 `Citations` 权限和外库引用。SDK 可按需启用 `msgvault` 与 `vault-service`。访问[外部资料](vault-sources.md)还要核对来源身份和用途授权。

在界面中保留用户看到的 `ScopeAccess`，通过 `Desk::team_access_at`、`grant_team_at` 和 `edit_team_at` 按原版本提交。名册已改动时请重新读取并确认，不要改发无版本条件的请求。

Linux、macOS 和 Windows 上均可使用 `desk::workspace::Migration::plan` 预览旧工作区或备份。先显示来源、`destination()` 和可选的未加密冷备份路径 `backup()`。用户首次确认后调用 `prepare`，向用户显示 `Prepared::review`。核对时 SDK 使用配套核心的 `user list`、`grants`、`session list` 和 `whoami` 读取新副本，检查所有者、根管理资格、失效凭据以及根与游标。再次确认后才调用 `Prepared::connect`。若其他进程占用目标路径或修改了默认工作区，重新核对选择。保留原目录和旧程序，详见[升级与恢复](migration.md)。

请在 [crates.io](https://crates.io/crates/mcbtodo-client) 核对可用的 SDK 版本。在项目的 `Cargo.toml` 中添加依赖，随应用保留 `Cargo.lock`。

```toml
[dependencies]
mcbtodo-client = "=0.12.0"
```

SDK 公开 `SDK_VERSION`、`WORKSPACE_IPC` 和 `WORKSPACE_CONTRACT`。本地命令探测和服务连接都使用同一契约。服务的构建号只供诊断，握手仍校验能力、票据、工作区类型与身份。每次操作继续约束根和世代。独立示例只依赖一个 SDK，源码归档测试使用 Cargo 归一化的候选包。

## 运行独立示例

本节示例连接 Linux 本机服务。macOS 和 Windows 的桌面连接方式见[独立桌面的写入和核对](#独立桌面的写入和核对)。

[示例清单](../examples/sdk-daily/Cargo.toml)只有一个直接依赖，使用独立工作区和锁文件。[示例程序](../examples/sdk-daily/src/main.rs)默认只读。加上一个可见任务的稳定 ID 才会申请完成该任务。可以从本仓库根目录运行下面的隔离演练。

```sh
cargo xtask smoke sdk
```

这个演练会在临时目录编译独立消费者，检查普通依赖和特性树，通过 CLI 创建样本并启动真实服务。它验证相互独立的窗口、重复提交、丢回复核对、计划审阅、权限收回、跨日以及离线重新打开。测试期间使用临时工作区和凭据。

要接入已有的本地测试服务，用调用者已有的绝对路径设置 `SOCKET` 和 `ROOT`，再执行以下命令。默认路径分别为 `$HOME/.mcbtodo/state/mcbtodo-daemon.sock` 和 `$HOME/.mcbtodo/vault`，当前选择也可能指向其他根。

```sh
cargo run --locked --manifest-path examples/sdk-daily/Cargo.toml -- "$SOCKET" "$ROOT"
```

在自己的项目里，开发期间可以把下方路径换成匹配的本地 SDK 目录。第三方工具无需依赖应用、终端、Desktop、Vault 或裸协议类型。

```toml
[dependencies]
mcbtodo-client = { path = "../mcbtodo/crates/client" }
```

### 创建会话

1. 本机连接的 `Endpoint::new(socket, root)` 接受绝对路径。[TLS 票据](scope-authorization.md#同机跨账号与跨设备)使用 `Client::connect(Endpoint::remote(), Credentials::from_file(ticket)?)`，或使用 `host::connect(paths, None, credentials)`。远程目标从票据读取，不解析本机库。默认每次 IPC 交换预算为 30 秒，`with_timeout` 可指定大于零、不超过 300 秒的期限。超时不会自动重试。
2. 需要指定身份时使用 `Credentials::from_file(ticket)`。文件应为私有普通文件。桌面或 CLI 主动选择继承设备环境时可以用 `Credentials::from_env()`。设置了 `MCB_SESSION` 时必须成功读取该票据，未设置时尝试本机管理凭据。[在线交接](scope-authorization.md)撤销本机用户的全部管理路径后，须用有效管理票据重新连接。凭据不会写入 SDK 的错误消息。
3. `Client::connect` 通过认证握手读取服务构建版本、工作区类型、能力和身份。后续请求固定根 ID 与世代。相同路径上换了工作区也不能沿用旧会话。需要同时核对设备清单时启用 `host` 并使用 `host::connect`。
4. `client.session(None)` 选择当前身份的默认 Scope。`session.in_scope(id)` 在服务核对后返回新对象。普通票据不能跳出其 Scope。`session.identity()` 读取当前授权，`client.capabilities()` 属于初始握手快照。服务仍会在实际执行时重新核对权限。

## 读写与恢复

[能编译的最小调用](../crates/client/README.md)和[跨进程场景](../examples/sdk-daily/tests/roundtrip.rs)演示了下面的边界。

| 调用 | 数据或副作用 | 权限与失败处理 |
|---|---|---|
| `board`、`refresh`、`query`、`resolve` | 只读。看板包括已完成项目，收件箱由单独查询提供 | 需 Read。权限撤回、会话关闭或工作区变化时应立即清空受影响的缓存 |
| `prepare_daily` | 本地生成不可变请求及请求 ID | 校验身份、Scope、时区和动作形状。保留完整根、世代、序号和摘要 |
| `preview` | 请求服务生成审阅内容，不提交 | 需 Write。凭据绑定请求 ID、动作顺序、时间、身份、范围与基线 |
| `submit`、`confirm` | 每次至多发送一个写请求，不自动读取看板 | 需 Write。单项允许并行排期，确认批量还需 Decide。保留原始结果 |
| `Session::receipt`、`Session::reconcile` | 只读。核对原 ID、根、世代、用户、会话、来源和 Scope | 需 Read。无可见回执仍可能有在途请求 |
| `Workspace::receipt`（`interactive`） | 按请求 ID 查原始回执。管理员可在所选范围核对同一根升级或恢复前的历史 | 普通会话限当前世代、本人、本会话和当前 Scope。历史游标不能用于跨世代重交 |
| `plans`、`review_plan`、`recheck_plan` | 只读列表及详情 | 需 Read。计划相关事实变化后应重新审阅 |
| `apply_plan`、`undo_plan` | 用相应状态的凭据执行计划决定 | 需 Decide。采纳后先重取详情取得新的撤销凭据。结果未知时核对计划状态及实际工作项 |
| `scope_access`、`review_grant`、`review_team_grant`、`review_revoke` | 读取授权快照，然后在本地形成审阅对象 | 快照需 Read。委派须由同一条有效个人或团队父授权完整覆盖 |
| `confirm_grant` | 用完整基线提交授权或撤销 | 管理会话或具备相应 Delegate 的普通会话。未知时重读授权快照并核对实际权限 |
| `changes` | 按提交分页读取变化数量和直接修改的工作项 ID | 仅使用管理凭据的根范围会话。每页 1 至 128 笔，不向 SDK 公开含验证信息的原始日志 |

工作区 IPC 12 中，`Identity::is_owner()` 表示当前连接已获管理权。目录条目 `AccessUser::is_owner()` 和 `ScopeMember::owner` 表示用户持有有效的根管理授权，可能来自多条个人或团队路径。普通票据始终保持普通权限，即使目录中同一用户已经具有管理资格。客户端应按当前连接检查操作权限。

在根 Scope 上，用 `Right::Manage` 单独授权，或与 `Right::Delegate` 一起授权。管理凭据可以通过 `review_grant` 的 `via` 参数选择本人持有、可委托且完整覆盖所需权限的父授权。省略 `via` 时生成独立授权。签发管理票据使用 `Workspace::issue_ticket(user, path, true)`，普通票据使用 `Workspace::open_session(user, path)`。管理权限变更后，重新读取会话和授权列表。

新建工作使用 `DailyAction::Add { title }`，归属当前范围。通过 `Receipt::created()` 取得新 ID，`DailyAction::Rename { item, title }` 修改标题。标题按自身的 UTF-8 字节数限制到 4096，不包含命令前缀。`Inbox` 和 `Require` 分别调整收件箱和前置依赖。SDK 拒绝新增任务和调整前置依赖的空白预览。即使依赖未改变，服务也必须明确告知原关系。预览错误不可转换成自动提交。

日常操作还支持完成、重新打开、截止日、设置或清空时间段、撤销。批量完成或重新打开分别接受最多 1,024 个同类动作。混合编辑通过计划完成。默认 SDK 可读取、采纳和撤销已有计划。需要创建与修订复杂草稿的终端和图形界面使用 `interactive` 的 `Workspace::plan` 和 `DeskAction`。

### 五种日常写入结果

| `SubmitOutcome` | 调用者下一步 |
|---|---|
| `Acknowledged(receipt)` | 可以显示已保存。`commit() == None` 也是有效的无净变化决定。之后单独刷新，刷新失败时只重试读取 |
| `Review(review)` | 展示变化和同时段提示，明确确认后才调用 `session.confirm(&review)`。改动内容要重新准备 |
| `NotSent(reason)` | 本地检查失败或还没开始发送，修正条件后再决定是否提交 |
| `Rejected(reason)` | 服务明确拒绝这次尝试。权限或基线已变化时先获取新观察 |
| `OutcomeUnknown { pending, reason }` | 请求可能已执行。只按原身份和请求核对，禁止自动换 ID 重试或改走本地写入 |

需要跨进程恢复时，可在发送前将 `prepared.pending().to_string()` 保存在宿主私有状态目录。它只记录来源、原请求 ID、根、世代、用户、会话及范围。它不含密钥、正文、动作或确认凭据。重启后解析为 `Pending`，在相同上下文里执行 `session.reconcile(&pending)`。这个标记不能恢复写请求。保留完整 `PreparedDaily` 的进程可在明确核对后选择原样重交。计划和授权各有独立的结果类型，不能用其对象 ID 查询日常回执。

### 多窗口与历史页

每个窗口保留自己的 `BoardSnapshot` 和选中项 ID。向 `refresh` 传 `None` 由服务按看板指定的时区计算当天日期，传 `Some(day)` 固定日期。更换 Scope、身份或时区时重新获取完整看板。增量仅应用到发起这次读取的确切快照，空刷新也会使旧响应失效。跨日重置整体替换，普通增量删除离开的项目，按 ID 更新行和计划。界面仍需在启动后台任务时记录窗口代次，忽略已关闭窗口及被用户更新选择取代的结果。

`Cursor` 的相等性衡量同一主体与范围下的持久化位置。视图日期与时区另行检查。只有处理完整一页后才能采用 `ChangePage::next_cursor()`。发生中断只保存最后一笔成功处理的 `ChangeBatch::cursor()`。历史进度与界面刷新进度分别维护。

## 独立桌面的写入和核对

Linux 上，`host::connect` 连接正在运行的服务，不要求本机另有核心程序。需要创建、恢复、升级或按需启动服务时，先调用 `host::installed()`。它会通过 `--build-info` 验证所选程序的身份和工作区契约，返回 `InstalledCore`，用 `path()` 读取实际路径。Linux 上 SDK 在探测和调用本地命令时使用同一个打开的程序文件。契约错误会在创建目标和准备状态目录前返回。

macOS 和 Windows 的桌面启用 `host` 和 `interactive`，通过 `Target::connect` 或 `Desk::calendar` 让 SDK 查找匹配的核心并启动[工作区子进程](../apps/mcbtodo/src/attached.rs)。`MCB_RUNTIME_DIR` 可指向核心程序所在目录的绝对路径。窗口分别持有状态和游标，同一进程内同一设备与工作区的窗口共用[私有管道](../crates/protocol/src/workspace/attached.rs)。`host::connect` 只能复用本进程中已建立的连接。具名会话不能代替所有者启动进程。最后一个连接释放后，子进程退出。

工作区准备失败时，通过 `desk::workspace::SetupIssue::classify` 取得错误类别并由客户端生成提示。`Target::connect(&paths, timezone, date, initial_name)` 用于空目录或当前格式的工作区。启动命令和服务使用同一个显式 HOME。核心升级命令无法打开旧数据库或配套 WAL 时返回 `66`。建库、恢复、升级或启动服务时确认资源占用返回 `69`。只有附着进程报告状态锁竞争 `75` 时，客户端才在原期限内等待另一个服务就绪。根或世代变化由协议中的 `RootChanged` 表达，需重新选择并连接。

[窗口适配器](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/src/workspace_client.rs)把工作 ID 和观察到的游标交给 `Desk::complete`。Desk 基于发起操作的身份、会话和范围准备请求，按钮、键盘与文本命令共享备妥请求的提交和历史记录逻辑。服务拒绝过期操作时，桌面不会用最新游标代替用户当时看到的版本。

普通编辑和资源管理共用 [写入流程](../crates/client/src/desk/writes.rs)。桌面来源固定为 `sdk`，Shell 为 `shell`，代理操作保留独立来源。窗口通过 `Desk::write_status()` 识别 `Ready`、`SavedAwaitingRefresh` 和 `Pending`。如果 `write_needs_refresh()` 返回真，收起已保存表单，只刷新视图。如果 `pending_write()` 返回标识，桌面继续核对原回执。仅在明确人工检查后可用 `dismiss_write` 结束跟踪。提示取自 `write_notice()`，不从对话文本判断成功与否。

[本机记录](../crates/client/src/desk/recovery.rs)只保存可解析的 `Pending`，按来源、根、世代、用户、会话和范围隔离。每次更新检查旧值，避免两个窗口清掉彼此的待核对记录。新进程查到回执后更新看板，不从标识重建撤销步骤。

计划没有日常回执。交互界面可以通过 `error.downcast_ref::<desk::UnconfirmedPlan>()` 识别未确认的计划变更。已有计划按返回的 ID 重新读取，新草稿需要核对计划列表。确认凭据在发出后失效，再次操作前需要重新审阅。Shell 管道对未确认的回执和计划都输出 `ok: null`，分别标为 `pending` 和 `plan_unconfirmed`。

### 指派与运行

`Session::scope_members()` 和 `Desk::scope_members()` 返回工作区管理者及当前范围的有效读者，仅提供账号 UUID、名称、是否有管理资格和 `can_execute`、`can_review`。按账号 ID 选择 `Performer::Member(id)`，按两项资格筛选执行者与复核人。范围切换、授权变化或读取失败时清空旧名单。历史身份不再可见时可显示编号，不能按同名账号重新关联。仅被当前范围收录的工作需要回到它的归属范围操作。

`Item::execution()` 与 `desk.view.rows[i].item.execution` 读取同一份[指派和运行记录](workspace-root.md#指派与实际执行)。用 `Desk::assign_work(id, assignment)` 设置角色，用 `Desk::update_runs(updates)` 一次提交多个不同工作项的 `RunUpdate::Start`、`Finish`、`Stop` 或 `Review`。开始前核对所选工作、账号和版本。只有写入状态恢复 `Ready` 且确认对应记录已经开始后，才能派发实际任务。服务端记录运行不会替用户启动 Agent，也不会自动完成工作。

用 `RunUpdate::Stop { item, run, at, reason }` 记录已停止的运行。先停止实际进程或人工确认中断，再提交这条记录。启动者仍有写入权限时只能由本人提交，失去全部有效写入权限后库主可代记。非空的 `reason` 最多 8192 个 UTF-8 字节，保存到 `Run::result`。终态 `RunStatus::Stopped` 无需复核。

## 终端、工具和桌面的操作入口

[各端操作对照表](sdk-consumers.md)列出工作区查询、日常提交、计划、授权、历史、Agent、设备偏好与 Markdown 的调用方和可选特性。按钮和快捷键使用 `DeskAction`，真实文本输入继续使用原有解析器。单根 CLI 和 MCP 通过 `workspace` 适配器读写。MCP 隐去指派和执行记录，不接受这些动作。服务端为 `workspace show` 和历史页生成同一份公开会话投影 `SessionInfo`，包含 `management` 和 `closed`，不发送 `verifier`。

## 按使用场景启用特性

| 使用场景 | Cargo 特性 | 入口和边界 |
|---|---|---|
| 连接已有服务，读取看板、提交日常操作、查询计划和授权 | 默认 | `Client::session` 创建会话，`Session::in_scope` 选择范围。写入使用准备好的请求与对应回执 |
| 在本机查找工作区和核心程序 | `host` | `host::connect` 只连接已有服务。`host::installed` 核对本地核心。桌面准备目录和按需启动还需 `interactive` |
| 交互终端、桌面或工具 | `interactive` | `DeskAction` 驱动控件，`Desk::complete` 提交完成操作。`model` 提供展示类型。通过 `Session::workspace()` 使用完整工作区接口，MCP 使用 `ToolSession` |
| 本机模型与 OpenCode 配置 | `native-agent` | 启用 `interactive` 和 Linux 原生适配器。SQLite 依赖用于读取设备配置 |
| 在 Linux 上读取 msgvault | `msgvault` | 启用 `interactive` 和按来源配置的邮件读取，保留原始对象身份 |
| 接入 Linux 资料服务 | `vault-service` | 启用 `interactive`，用 `Desk::sources` 选择来源，按目录、正文、引用和 Agent 用途分别授权 |
| 连接 Linux Markdown 服务 | `markdown` | `daemon_client::markdown` 与 `runtime` 提供具名操作，`calendar_format` 负责显示 |
| 核心 CLI 的独占本地执行 | `terminal` | 仅 CLI 可以在首次确认无监听者时选择宿主回调。具名票据、在线失败和未知结果均不会切换执行器 |

在线 Markdown 的 `daily`、`WorkspacePaths`、`DailyQuery` 和 `DailyResult` 可以从 `mcbtodo_client::daemon_client::markdown` 一起导入。所有 SDK 特性都排除核心存储。

核心内部的 [mcbtodo-local](../crates/local/src/lib.rs) 负责离线操作，其 `LocalMarkdown` 不提供 `commands()` 或 `queries()`。完成事件通过 `completion_page` 分页导出，通过 `import_completion` 逐条导入。逻辑同步依次使用 `export_logical_sync`、`preview_logical_sync` 和 `apply_logical_sync`，确认时使用预览给出的摘要。Unix 上执行或恢复工作项迁移还需传入设备的 `WorkspacePaths`，由核心取得状态锁和提案锁并检查相关历史。

默认 SDK 的正常依赖仍通过协议间接包含 `mcbtodo-workflow`、`mcbtodo-ports` 和 Linux 平台适配。它不含应用层、Vault、工作区 SQLite 存储、执行器、终端或 GUI。桌面默认启用 `host,interactive,native-agent,markdown,msgvault`，并通过 `vault-sources` 启用 `vault-service`。[桌面仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 在 [Cargo.toml](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/Cargo.toml) 中精确锁定 crates.io 发布的 `mcbtodo-client`，从自己的 `Cargo.lock` 独立构建。变更 SDK 时先在本仓库验证并发布，再更新桌面的依赖和锁文件。运行时通过 SDK 连接配套的核心服务。

## 验证与切换

```sh
cargo test --locked -p mcbtodo-client --test sdk_daily
cargo tree --locked --manifest-path examples/sdk-daily/Cargo.toml -e normal
cargo tree --locked --manifest-path examples/sdk-daily/Cargo.toml -e features
cargo xtask smoke sdk
cargo xtask verify
cargo xtask ci
```

在已安装匹配核心的环境，设置 `MCB_RUNTIME_DIR` 为其程序目录的绝对路径，取消设置 `MCB_SESSION` 和 `MCB_VAULT` 后运行 `cargo test --locked -p mcbtodo-client --all-features --test desktop_host -- --ignored`。该[测试](../crates/client/tests/desktop_host.rs)只使用临时工作区，覆盖窗口间读取、排期、完成、撤回和重开，不启动 GPUI 窗口。

用两份可信的外部程序复验。指定 `MCB_INCOMPATIBLE_CORE` 为其他 IPC 的核心路径，`MCB_COMPATIBLE_CORE` 为同一 IPC 但不同发行版本的核心路径，执行 `cargo test --locked -p mcbtodo --test sdk_mixed -- --ignored`。前者验证双向拒绝写入且游标不动，后者在替换服务后继续使用同一会话核对原回执、去重并写入。只使用临时数据。

切换前先核对未决写入，备份并退出旧服务。按[服务切换步骤](../deploy/systemd/README.md)重启服务。IPC 改变时必须同时更新使用旧协议的客户端。保留新提交，不要用旧数据库覆盖。
