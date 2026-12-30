# 用 Rust SDK 接入单根工作区

「全片试放」依赖「核对字幕」。放映员的窗口上有两项工作，当前却只有一项能开始。用 `mcbtodo-client` 读取服务算出的就绪状态，让校对员核对后提交完成，再把服务回执中的解锁结果通知放映员。两个窗口都不需要打开 SQLite。

[第一次运行](#运行独立示例) · [提交后断线](#五种日常写入结果) · [桌面接入](#独立桌面的写入和核对) · [本机提问](#由人在本机项目中发起提问) · [会话接续](#会话接续) · [单项执行](#只开放一项工作的执行记录) · [可选特性](#按使用场景启用特性) · [版本与升级](compatibility.md#已有工作区)

## 运行独立示例

**想先看到结果**，在 Linux 上按[两个终端的影展练习](../examples/sdk-daily/README.md)从临时空库开始。使用 [0.12.4 发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.4)中的核心程序和 `mcbtodo-client-0.17.0.tar.gz`，也可以使用源码中的 `examples/sdk-daily`。练习包含一次取消、一次确认和一次撤回。

| 演练进度 | `sdk-daily` 看到的看板 | 从服务核对 |
|---|---|---|
| 新建 SQLite 工作区 | `0 visible items at sequence 0` | 还没有工作 |
| 添加两项工作和前置关系 | `2 visible items at sequence 2` | `why` 指向尚未完成的字幕核对 |
| 预览后取消 | 仍然是 2 | 试放仍然受阻 |
| 本人确认字幕核对已完成 | `2 visible items at sequence 3` | `next` 显示试放就绪 |
| 撤回这次完成 | `2 visible items at sequence 4` | 试放再次受阻，原完成回执仍是第 3 次提交 |

**想写自己的程序**，从[能独立编译的看板读取](../crates/client/README.md#install)开始。默认 API 是阻塞式的，在界面后台线程调用。它只连接已有服务。它不会初始化库、拉起守护进程、加载模型配置或自动重试写入。只想查阻塞原因时，用[核心命令行](first-project.md#看见依赖的影响)即可。

**已有应用**，在应用的 `Cargo.toml` 中添加并保留自己的 `Cargo.lock`。

```toml
[dependencies]
mcbtodo-client = "=0.17.0"
```

SDK 0.17.0、Desktop 0.17.0 配套核心 0.12.4。先比对 `mcbtodo --build-info` 与 SDK 的 `WORKSPACE_IPC`、`WORKSPACE_CONTRACT`，应为 `13` 与 `segments-v2.plan-set-v2.vault-v1.errors-v1`。`SDK_VERSION` 标识实际链接的包版本。服务端构建号可供排查，握手还会验证能力、票据、库类型和身份。遇到旧进程先查看[配套关系](compatibility.md#当前组合)，不要直接转换数据库。

### 创建会话

1. **选服务。** Linux 同一系统账号使用 `Endpoint::new(socket, root)`。两个参数依次为套接字和工作区目录的绝对路径。使用[远程 TLS 票据](scope-authorization.md#同机跨账号与跨设备)时选 `Endpoint::remote()`，地址与信任根来自票据。不要混入本地路径。远程失败不能自动改用本机库。
2. **选身份。** 要求具名身份时用 `Credentials::from_file(ticket)` 读取私有票据。允许继承环境的应用可用 `Credentials::from_env()`。设置了 `MCB_SESSION` 就必须能读取该票据，未设置时才尝试本机管理凭据。[管理权交接](scope-authorization.md)后，本机账号若已失去全部管理路径，须使用有效管理票据。
3. **连接并选范围。** `Client::connect(endpoint, credentials)` 认证并固定根 ID 和世代。`client.session(None)` 选择当前身份的默认 Scope。`session.in_scope(id)` 通过服务核对后返回新会话，普通票据受已授权范围限制。启用 `host` 后也可用 `host::connect` 检查设备选择。
4. **读取当前授权。** `client.capabilities()` 表示握手时的服务能力，`session.identity()` 给出当前身份。服务在执行请求时仍会复核权限。默认每次 IPC 交换从连接到回复共 30 秒，`Endpoint::with_timeout` 可指定大于零且不超过 300 秒的期限。超时后按调用结果核对。

## 读写与恢复

### 从字幕核对走到试放

[示例程序](../examples/sdk-daily/src/main.rs)把读取和确认拆开。读到 `2 visible items` 只能说明当前范围里有两行，不能据此计算就绪数量。

1. `session.board(None, zone)` 取得窗口快照。按 `Row::id()` 选定字幕，查看试放行的 `ready()` 和 `blocked_by()`。详细查询可能只返回不可见前置的数量，要保留这种遮蔽。
2. `session.prepare_daily(board.cursor(), board.timezone(), [DailyAction::Complete(item)])` 在本地生成不可变请求。`session.preview(&prepared)` 取得 `DailyReview`。展示工作、`changes()` 和 `conflicts()`，取消时丢弃审阅对象。失败时不能跳过预览直接写。
3. 人确认后先私下保存 `review.pending().to_string()`，再调用一次 `session.confirm(&review)`。用户改变选项、身份、材料或工作范围时重新审阅。旧凭据失效后，不把最新游标套到旧决定上。
4. 确认成功后，`receipt.completed()` 给出已完成的工作，`receipt.unlocked()` 包含刚解锁的试放。按工作 ID 关联视图，再刷新最新看板。试放仍需要人实际执行。

| 要回答的问题 | 使用的标识 | 对应入口 |
|---|---|---|
| 哪项工作挡着试放 | 工作编号 `ItemId` | `board.get(id)`、`Row::blocked_by()` |
| 当时的请求是否已保存 | 请求编号 `RequestId` 或私有 `Pending` | `session.receipt(id)`、`session.reconcile(&pending)` |
| 撤回哪一次完成 | 回执中的 `CommitId` | 基于新看板准备 `DailyAction::Undo(commit)`，重新预览和确认 |

撤回会保留完成时的回执。后续修改或已完成的后继可能阻止撤回。可对照[撤回一次完成](first-project.md#撤回一次完成)和[历史回执](workspace-root.md#撤回和核对历史)。

### 五种日常写入结果

| `SubmitOutcome` | 调用者下一步 |
|---|---|
| `Acknowledged(receipt)` | 可以显示已保存。`commit() == None` 也是有效的无净变化决定。之后单独刷新，刷新失败时只重试读取 |
| `Review(review)` | 展示变化和同时段提示，明确确认后才调用 `session.confirm(&review)`。改动内容要重新准备 |
| `NotSent(reason)` | 本地检查失败或还没开始发送，修正条件后再决定是否提交 |
| `Rejected(reason)` | 服务明确拒绝这次尝试。权限或基线已变化时重新读取并核对当前状态 |
| `OutcomeUnknown { pending, reason }` | 请求可能已执行。只按原身份和请求核对，禁止自动换 ID 重试或改走本地写入 |

需要跨进程恢复时，可在发送前将 `prepared.pending().to_string()` 保存在宿主私有状态目录。它只记录来源、原请求 ID、根、世代、用户、会话及范围。它不含密钥、正文、动作或确认凭据。重启后解析为 `Pending`，在相同上下文里执行 `session.reconcile(&pending)`。这个标记不能恢复写请求。未确认前不要再次发起该操作。计划和授权各有独立的结果类型，不能用其对象 ID 查询日常回执。

### 连接、确认或刷新出错时

先从 `SubmitOutcome` 判断本次结果是否已知，再用 `ClientError::as_str()` 和 `reason()` 区分原因。`interactive` 的工具适配层可以从错误链取 `workspace::WorkspaceError`。`phase` 区分 `NotSent`、`Rejected`、`Unknown` 与 `ReadFailed`，只有 `Unknown` 的 `recovery()` 返回需要核对的操作。协议字段见[错误契约](error-contract.md)。

| 观察 | 下一步 |
|---|---|
| 能连上，但看板为空 | 核对 `session.identity()`、根、世代和选中的 Scope。不要因看不到旧工作就重新建库 |
| `Unavailable`、`Timeout` 或 `Incompatible` | 检查目标、服务日志、IPC 与工作区契约。对写入先看阶段，超时本身无法排除已提交 |
| `Authentication` 或 `PermissionDenied` | 停用受影响的控件，移除失去授权的缓存。核对具名会话和当前授权，不要换成本机库主 |
| `RootChanged` 或 `ContextMismatch` | 停止使用旧快照，重新选库和身份。保留原请求的核对线索 |
| `Rejected` 且 `is_conflict()`，或 `StalePlanProof` | 读取新的工作、计划与阻断项，由人重新作决定。计划重开后要重新审阅 |
| `ReceiptUnavailable`、核对失败或回包无法关联 | 原请求继续待核对。不能从当前工作状态推断上次提交结果 |
| 已保存但刷新或本机清理失败 | 保留成功状态，分别提示重新读取或清理本机记录。不要再提交 |

不要通过匹配错误的展示文本分派。断流、核对和撤权的实际检查见[独立服务测试](../examples/sdk-daily/tests/roundtrip.rs)。

### 按操作查权限与副作用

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

工作区 IPC 13 中，`Identity::is_owner()` 表示当前连接已获管理权。目录条目 `AccessUser::is_owner()` 和 `ScopeMember::owner` 表示用户持有有效的根管理授权，可能来自多条个人或团队路径。普通票据始终保持普通权限，即使目录中同一用户已经具有管理资格。客户端应按当前连接检查操作权限。

在根 Scope 上，用 `Right::Manage` 单独授权，或与 `Right::Delegate` 一起授权。管理凭据可以通过 `review_grant` 的 `via` 参数选择本人持有、可委托且完整覆盖所需权限的父授权。省略 `via` 时生成独立授权。签发管理票据使用 `Workspace::issue_ticket(user, path, true)`，普通票据使用 `Workspace::open_session(user, path)`。管理权限变更后，重新读取会话和授权列表。

新建工作使用 `DailyAction::Add { title }`，归属当前范围。通过 `Receipt::created()` 取得新 ID，`DailyAction::Rename { item, title }` 修改标题。标题按自身的 UTF-8 字节数限制到 4096，不包含命令前缀。`Inbox` 和 `Require` 分别调整收件箱和前置依赖。SDK 拒绝新增任务和调整前置依赖的空白预览。即使依赖未改变，服务也必须明确告知原关系。预览错误不可转换成自动提交。

日常操作还支持完成、重新打开、截止日、设置或清空时间段、撤销。批量完成或重新打开分别接受最多 1,024 个同类动作。混合编辑通过计划完成。默认 SDK 可读取、采纳和撤销已有计划。需要创建与修订复杂草稿的终端和图形界面使用 `interactive` 的 `Workspace::plan` 和 `DeskAction`。

### 排期、计划与材料版本

`Session::week(date, zone)` 在当前范围内每个可见工作 ID 返回一条，包含归属、目标范围、授权提示、截止日、首日和周内分段。查看全部排期用 `Item::segments()`，`scheduled()` 只返回第一段。`DailyAction::Segments` 整体替换，空数组清空。界面移动或撤排单段时，先匹配原起止时间，保留其他段，详见[分段规则](workspace-segments.md)。库主工作台可用 `Desk::my_week` 汇总多范围，`draft_week_deadlines` 一次只为审阅过的目标组保存草稿，再刷新其他组。

用 `PlanReview::issues()` 展示阻断项，行号存在时从 1 开始。即使原因尚未识别也要阻止确认。`conflicts()` 是允许重叠的提示，可能隐藏其他范围的具体信息。确认前核对计划身份、有效内容、选中项与当前阻断状态，不能只比凭据字符串。

启用 `interactive` 后，成功调用 `Workspace::notes()` 会为同一会话及其克隆的后续草稿绑定最近的阅读依据。`PlanReview::basis()` 给出按顺序记录的链接、资源和修订。`omitted_count()` 非零时请提示遗漏，未记录依据的计划可能返回 `None`。材料改变后须重读并重新起草，刷新凭据不能代替这一步。

`Desk::scan_materials` 结束且最终核权成功后，才能使用收集到的匹配。`ResourceEdit::Revise` 修改现有文档时传入读到的 `expected_revision`，新地址用 `None`。跨库资料的目录、正文、引用和 Agent 使用权分别检查，详见[资料来源](vault-sources.md)。

### 多窗口与历史页

每个窗口保留自己的 `BoardSnapshot` 和选中项 ID。向 `refresh` 传 `None` 由服务按看板指定的时区计算当天日期，传 `Some(day)` 固定日期。更换 Scope、身份或时区时重新获取完整看板。增量仅应用到发起这次读取的确切快照，空刷新也会使旧响应失效。跨日重置整体替换，普通增量删除离开的项目，按 ID 更新行和计划。界面仍需在启动后台任务时记录窗口代次，忽略已关闭窗口及被用户更新选择取代的结果。

`Cursor` 的相等性衡量同一主体与范围下的持久化位置。视图日期与时区另行检查。只有处理完整一页后才能采用 `ChangePage::next_cursor()`。发生中断只保存最后一笔成功处理的 `ChangeBatch::cursor()`。历史进度与界面刷新进度分别维护。

## 独立桌面的写入和核对

先让用户选定工作区。启用 `host,interactive` 后，用 `desk::workspace::Target::discover` 区分当前格式的目录、空目录和需要准备副本的旧库。保留用户核对过的目标，连接失败时不要静默新建另一套库。

Linux 上，`host::connect` 连接正在运行的服务，不要求本机另有核心程序。需要创建、恢复、升级或按需启动服务时，先调用 `host::installed()`。它会通过 `--build-info` 验证所选程序的身份和工作区契约，返回 `InstalledCore`，用 `path()` 读取实际路径。Linux 上 SDK 在探测和调用本地命令时使用同一个打开的程序文件。契约错误会在创建目标和准备状态目录前返回。

Windows 桌面和 macOS 社区构建启用 `host` 和 `interactive`，通过 `Target::connect` 或 `Desk::calendar` 让 SDK 查找匹配的核心并启动[工作区子进程](../apps/mcbtodo/src/attached.rs)。本机部署可把 `MCB_RUNTIME_DIR` 设为核心程序所在目录的绝对路径。Windows 把 `mcbtodo.exe` 放在桌面程序旁，macOS 把 `mcbtodo` 放在 `.app` 旁。本机核心发现不搜索 PATH。窗口分别持有状态和游标，同一进程内同一设备与工作区的窗口共用[私有管道](../crates/protocol/src/workspace/attached.rs)。`host::connect` 只能复用本进程中已建立的连接。具名会话不能代替所有者启动进程。最后一个连接释放后，子进程退出。

Android 由应用宿主先打开私有库，SDK 核对根后附着到进程内服务。建库与导入由应用宿主负责。

工作区准备失败时，通过 `desk::workspace::SetupIssue::classify` 取得错误类别并由客户端生成提示。`Target::connect(&paths, timezone, date, initial_name)` 用于空目录或当前格式的工作区。启动命令和服务使用同一个显式 HOME。核心升级命令无法打开旧数据库或配套 WAL 时返回 `66`。建库、恢复、升级或启动服务时确认资源占用返回 `69`。只有附着进程报告状态锁竞争 `75` 时，客户端才在原期限内等待另一个服务就绪。根或世代变化由协议中的 `RootChanged` 表达，需重新选择并连接。

[窗口适配器](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/4c177f998fc8eaf36f76a68b21135896d5aeffca/src/workspace_client.rs)把工作 ID 和观察到的游标交给 `Desk::complete`。Desk 基于发起操作的身份、会话和范围准备请求，按钮、键盘与文本命令共享备妥请求的提交和历史记录逻辑。服务拒绝过期操作时，桌面不会用最新游标代替用户当时看到的版本。

普通编辑和资源管理共用 [写入流程](../crates/client/src/desk/writes.rs)。桌面来源固定为 `sdk`，Shell 为 `shell`，代理操作保留独立来源。窗口通过 `Desk::write_status()` 识别 `Ready`、`SavedAwaitingRefresh` 和 `Pending`。如果 `write_needs_refresh()` 返回真，收起已保存表单，只刷新视图。如果 `pending_write()` 返回标识，桌面继续核对原回执。重启后 `pending_reason()` 可能为空，仍需核对标记。`write_cleanup_failed()` 单独报告本机清理失败。仅在明确人工检查后可用 `dismiss_write` 结束跟踪。提示取自 `write_notice()`，不从对话文本判断成功与否。

[本机记录](../crates/client/src/desk/recovery.rs)只保存可解析的 `Pending`，按来源、根、世代、用户、会话和范围隔离。每次更新检查旧值，避免两个窗口清掉彼此的待核对记录。新进程查到回执后更新看板，不从标识重建撤销步骤。

计划没有日常回执。交互界面可以通过 `error.downcast_ref::<desk::UnconfirmedPlan>()` 识别未确认的计划变更。已有计划按返回的 ID 重新读取，新草稿需要核对计划列表。确认凭据在发出后失效，再次操作前需要重新审阅。Shell 管道对未确认的回执和计划都输出 `ok: null`，分别标为 `pending` 和 `plan_unconfirmed`。

### 指派与运行

`Session::scope_members()` 和 `Desk::scope_members()` 返回工作区管理者及当前范围的有效读者，仅提供账号 UUID、名称、是否有管理资格和 `can_execute`、`can_review`。按账号 ID 选择 `Performer::Member(id)`，按两项资格筛选执行者与复核人。范围切换、授权变化或读取失败时清空旧名单。用 `Desk::team_duties_at` 对照当前审阅的授权快照查看职责。历史身份不再可见时可显示编号，不能按同名账号重新关联。仅被当前范围收录的工作需要回到它的归属范围操作。

`Item::execution()` 与 `desk.view.rows[i].item.execution` 读取同一份[指派和运行记录](workspace-root.md#指派与实际执行)。用 `Desk::assign_work(id, assignment)` 设置角色，用 `Desk::update_runs(updates)` 一次提交多个不同工作项的 `RunUpdate::Start`、`Finish`、`Stop` 或 `Review`。开始前核对所选工作、账号和版本。只有写入状态恢复 `Ready` 且确认对应记录已经开始后，才能派发实际任务。服务端记录运行不会替用户启动 Agent，也不会自动完成工作。

用 `RunUpdate::Stop { item, run, at, reason }` 记录已停止的运行。先停止实际进程或人工确认中断，再提交这条记录。启动者仍有写入权限时只能由本人提交，失去全部有效写入权限后库主可代记。非空的 `reason` 最多 8192 个 UTF-8 字节，保存到 `Run::result`。终态 `RunStatus::Stopped` 无需复核。

### 只开放一项工作的执行记录

人先指派具名成员，再由可信宿主选择归属 Scope 和唯一的工作 UUID。通过 [MCP 单项执行](mcp-daily.md#allow-run) 交给受托程序时，宿主持有普通成员的 `read,write` 票据，只向受托方提供这条 stdio 连接。票据本身仍有常规读写能力。同一系统账号下能任意启动进程的程序也可能从其他路径访问文件。

启用 `interactive`，用 `workspace::ToolSession` 连接在线服务。每次操作从同一个连接取 `workspace()`。保留原身份、根、世代、会话和 Scope。

1. 调用 `run_status(item)`，检查 `can_start`，保存完整 `base`。仅有 `ready` 不代表有权执行。开始前生成本次运行的 `run` 和单独的 `request_id`。
2. 用 `submit_run(item, base, request_id, run, AssignedRun::Start)` 发一次请求。取得 `Running` 的回执后，才按人的委托开展工作。
3. 交付前重读状态，要求 `can_finish` 且 `run` 匹配。使用新的请求编号和当前基线提交 `AssignedRun::Finish { success, result }`。成功进入 `PendingReview`，由人另行复核。实际工作已停止时可以用 `AssignedRun::Stop { reason }`。
4. 遇到 `WorkspaceError` 的 `Phase::Unknown`，按原始四项键调用 `run_receipt(item, request_id, run, operation)`。操作为 `RunOperation::Start`、`Finish` 或 `Stop`。只认可原事务的回执，查不到、身份变化、被撤权或信息不相符都不能推定未执行。不要根据当前运行状态补发请求。

### 由人在本机项目中发起提问

Linux 桌面启用 `host,native-agent`。先读[由人安排工作](human-led-work.md)，使用本地库主的 `Desk::calendar` 窗口。人在桌面选择 Codex 或 OpenCode 时，默认工作入口是选择本机项目。Windows、macOS、Android、远程或具名成员会话均不提供此入口。Shell 和 TUI 沿用自己的[程序接入](agent-programs.md)。

1. 检查 `can_select_project_agent()`。用 `review_agent_project("codex", path)` 或 `review_agent_project("opencode", path)` 解析绝对目录与桌面 PATH 中的可执行文件。向本人展示返回的 `agent()`、`path()` 和 `program()`。核对程序、项目规则和可能的费用。**项目目录仅是起点。本机程序可以接触当前系统账号可读写的文件、工具、已有登录和模型配置，可能联网。**
2. 本人确认后调用 `select_project_agent(project)`，再从 `agent_project().cloned()` 保存已激活的接收方，绑定当前稿件。选择时不启动进程、不复制登录资料、不更改已保存的受限连接。每次激活创建新的会话身份。切换聊天或范围后须重新选项目。不要把旧稿悄悄改交新的接收方。
3. 用户检查提问、附件、工作和技能后，在工作线程调用 `ask_checked(DeskAction::Ask { prompt, focus }, &skills, |_| Ok(()))`。设备与服务端均需允许发送和使用工具。SDK 按当前身份、会话、项目目录和程序再次核对。只有本人主动发送的输入能走此入口。不要把收件、远程请求、自动任务或归档文本交给这条路径。
4. 本机 Codex 使用 `app-server`，OpenCode 使用 `acp`，从原生设置选择模型，`active_model()` 初始为 `None`。程序继承正常工作环境，SDK 移除应用控制变量，包括 `MCB_SESSION`。它不会代替用户启用自动批准。用同一窗口的 `agent_approval()` 展示当前请求的完整详情，按本人决定调用一次 `answer_agent(id, allow)`。原生程序已有的权限仍然生效，界面无法保证每个操作都会弹出请求。
5. 停止时调用 `cancel_agent()`。已执行的操作无法撤回。按本轮 `question_progress()` 处理结果。`NotSent` 可保留原输入，`Unknown` 先核对程序历史、项目文件和回执，`Received` 通过 `question_reply()` 取本轮回复。重复提问不能按相同文字匹配旧答案。程序提前退出时在同一目录打开原生程序，检查设置、登录和权限。

需要把材料交给项目时，在桌面按 Ctrl+L 打开会话，选择项目，再通过「附上工作」「添加材料」或技能选择器逐项核对可分享的内容和版本，最后主动发送。更换接收方、重新选择同一项目或材料变化时，重新检查后再发送。

资料页 Q 和私人收件的「预览一次性提问」使用 `review_for_agent`。这两个入口在发送前后复核正文和用途授权，禁止工具、草案及线程续用，不写入会话。编码后的正文与问题合计最多 64 KiB。项目程序可以使用工具和原生历史，因此要走一次性问答，须明确选择「改用受限连接」，对应 SDK 的 `AgentSelection`。接受前展示正文与目的地，放弃审阅对象即可取消，只有显式 `ask` 才会发送。模型提供方仍可能保留输入。界面不得自动切换或转发原文。后台任务沿用独立授权和受限连接。

### 绑定本机模型服务

在 Linux 启用 `native-agent` 后，用 `Desk::service_options(agent)` 列出本机服务和其他绑定程序。新程序可选已有服务，模型为空表示尚未绑定。显示服务名、回环地址和其他程序，由用户为当前程序选择模型和默认项。把原选项、编辑后的服务和用户核对过的程序列表传给 `Desk::save_service_binding(agent, previous, draft, peers)`。新增服务时使用 `None`，绑定已有服务时传原条目。其他程序同步修改后若保存失败，重新读取并核对，避免把旧决定套到新地址。

Codex、OpenCode、Pi、OMP 可以共享地址，模型和默认项分别保存。Pi 和 OMP 默认只用于受限的单轮文字提问。Windows、Android 和未启用此特性的构建均返回不支持原生 Agent。客户端应保留本机记录能力，隐藏不可用的连接动作。详见[本机连接与旧设置](scope-shell.md#连接-opencode-和-codex)。

### 对接原生会话

以下接口需要配套开发版 SDK。程序在 Linux 桌面端的工作线程中运行。前端调用 `Desk`，无需拼接原生请求，也无需统一四种程序的事件格式。

| 接收方 | 协议实现 | 前端需要处理的区别 |
| --- | --- | --- |
| Codex | [App Server](../crates/agent-codex/src/app_server.rs) 对照 [Codex TUI](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/tui/src/app_server_session.rs) | 按线程、轮次和请求号分派事件。保留同一授权的空闲连接，允许独立对话同时运行。断开后只能核对同一轮的历史，无法确认完整回复时保持待核对 |
| OpenCode | [进程适配](../crates/agent-opencode/src/lib.rs) 对照 [官方 ACP 实现](https://github.com/anomalyco/opencode/blob/v2.7.0/packages/cli-rs/crates/acp/src/lib.rs) | 会话打开后仍可收到命令更新。按程序给出的选项作答，只授予这一次批准的权限 |
| Pi | [PiSession](../crates/agent-pi/src/lib.rs) 对照 [官方 RPC](https://github.com/earendil-works/pi/blob/v1.12.0/packages/coding-agent/docs/rpc.md) | 请求被受理和回复结束是两个事件。`/session` 显示程序回报的会话统计 |
| OMP | [OmpSession](../crates/agent-omp/src/lib.rs) 对照 [官方 RPC 模式](https://github.com/can1357/oh-my-pi/blob/v19.9.0/packages/coding-agent/src/modes/rpc/rpc-mode.ts) | 启动先协商版本与帧上限，处理分片。`/tools` 与 `/context` 使用本地查询 |

1. 用 `visit_agent_completions` 读取当前连接已确认的候选。切换接收方后重新取值。候选只填入草稿，安装程序本身不表示特定命令可用。
2. `agent_session_continuity()` 返回 `None` 时隐藏开关。Pi、OMP 支持的 `Some((enabled, active))` 中，前者表示已选择保留纯文本上下文，后者表示连接仍可用。用户显式选择后调用 `set_agent_session_continuity(true)`。关闭时传 `false`。带工作、技能或附件的调用独立运行。客户端把摘录或交接单拼进普通文本时，SDK 无法从字符串判断来源。如果 `agent_session_continuity()` 返回 `Some`，此类提问用 `ask_checked` 独立发送，只有允许保留的纯文字才用 `ask_interactive`。其他程序仍按其审批能力选择接口。过期时检查 `agent_session_expired()`，提示用户重新选择，不自动把本地历史交给程序。
3. 先看 `question_progress()`，再按 `Desk::agent_failure_code(&error)` 给出对应操作。原始服务响应可能带有敏感信息。未收到结束确认时保留已经显示的正文和工具记录，不把未知结果当成可以重试的失败。切换聊天、恢复连接和核对回执都不重新发送用户问题。

Codex 的 `interrupt_confirmed` 要求对应的 `turn/interrupt` 应答与 `turn/completed` 的 `interrupted` 状态都已收到。`interrupt_unconfirmed` 表示未获得这两项证据，`history_unconfirmed` 表示断线后无法核实完整历史。这些状态都不会授权重新提交。

`write_unconfirmed` 表示工作区写操作已经交出，但未拿到写入回执。即使程序正常回答或确认停止，也应提示用户核对原请求及实际改动。保留已获授权的文字和工具记录，暂停续发。`session_expired` 表示已选择保留的临时会话结束，请用户关闭接续开关或重新开启。服务解绑、换址或权限变化后，旧会话不能自动恢复。

前台请求和补充指令分别核对。Codex 撤销某个审批时要同时匹配线程和原始请求号。没有收到同一轮补充的成功回执时，待发消息仍留在本机。Linux 受限 OpenCode 会话由工作台生成本地标题，关闭程序自身的标题生成以免多发一次正文。

### 原生程序看得到项目却读不到工作时

项目规则或技能能被发现，不能证明程序已经访问看板。以实际返回的工作身份和原请求回执为准。原生客户端可能禁止工具连接本机服务。先在同一项目用同一程序和原生设置复核。若只需要报告某项工作的进度，由人先指派并开启[单项执行](#只开放一项工作的执行记录)，把可信宿主提供的 stdio 通道接到项目的原生 MCP 配置。核对项目来源和工具权限，仅在同意后启用。不要把票据、配置密钥或数据库路径作为提问内容，也无须放宽数据库目录的写权限。结束后停用该连接并撤销专用会话。

### 让 Codex 在只读项目中提交一次执行结果

1. 库主先[指派一项工作](workspace-root.md#指派与实际执行)。当前桌面窗口选择该工作的归属 Scope。由可信宿主持有对应具名成员的会话，启动[单项通道](mcp-daily.md#allow-run)。只把这条连接配置给该项目。项目配置若要求信任，先检查程序、启动命令和工具清单，再由本人决定是否信任。保留原生的逐次审批。
2. 每次写入都先让 Codex 在本轮调用同一服务的 `run_status`。紧接着只发起一个 `run_start`、`run_finish` 或 `run_stop`。SDK 核对在途调用、服务、实际参数、库与世代、工作及执行成员。收到「Codex · MCP 单项执行」时，展示完整详情，由人决定本次是否允许。SDK 不申请记住决定。缺少状态、调用并发无法区分、版本变化或出现登录表单时停止核对，不代填表单。
3. 例如开始后用 `run_receipt` 查原请求，再重新读 `run_status`，核对同一运行后单独批准交付。保存运行号、操作和每次请求号。中断后先查回执，不重复提交。交付成功进入 `pending_review`，工作仍须由人验收。需要收回时，先停用项目连接，由宿主关闭通道并撤权。已执行的步骤仍需核对。

## 会话接续

SDK 0.17.0 提供以下接口。使用注册表包时锁定 `mcbtodo-client = "=0.17.0"`，使用便携 SDK 时选择核心 0.12.4 随附的归档。两者的[清单](../crates/client/Cargo.toml)都在 `[package.metadata.mcbtodo]` 下声明 `conversation-api = 1`。已有应用从 0.15.0 升级后须重新编译，原有 `ask_checked` 可继续使用。

### 保留原讨论，另试一版字幕

启用 `interactive`。用 `Desk::conversation_id()` 记下原会话，`archived_messages(chat)` 可以读取当前窗口已加载的其他会话。记录只供本机查看。切换用户、工作区、世代或范围，或失去读取权时，移除之前的显示和缓存。

为待发送的会话显示标题时，把用户原始输入交给 `Conversation::suggested_title(message)`，避免把展开后的材料或工具结果带到侧栏。仅含引用的普通提问会显示为「引用消息」。标题也可能含用户写下的私人内容。

假设当前会话有两次提问和两次回复，依次排成四条消息。调用 `fork_conversation(2, "试用短字幕")` 会保留头两条，切到新会话并返回新编号。原会话仍有四条。参数 `keep` 是保留的消息条数，可取下一条用户提问的从零开始的位置，或完整回复后的末尾。末轮待核对时只能选更早的提问。发送中、有待确认的决定或草稿、记录未保存或被其他窗口改动时，先处理原会话，再重新选择。

分支复制所选消息的文字和显示用的发言者、模型名。工具记录、计划关联、审批、项目选择和原程序的会话均不随之转移。新提问前重新选择接收方。模型需要前文时，让本人核对并明确附上所需摘录。[分支测试](../crates/client/src/desk/conversations/tests/continuity.rs)涵盖并发修改和未结轮次。

### 选择是否保留较早正文

本机每个会话保留最近 100 条消息。需要继续翻阅时，在有本机记录目录的工作台调用 `earlier_text()` 取得快照，用 `enabled()` 查看是否已开启保留。默认关闭。向 `change_earlier(&snapshot, change)` 传入 `EarlierChange` 后，使用返回的新快照。遇到其他窗口修改时重新读取，请本人重新确认。

| 选择 | 本机效果 |
|---|---|
| `Enable` | 从此保留移出最近 100 条的合格正文，无法补回之前丢弃的文字 |
| `Pause` | 停止追加，保留已存正文 |
| `Clear` | 清空这份较早正文和遗漏计数，同时关闭追加。最近消息和模型提供方的记录不受影响 |

`EarlierText::lines()` 从旧到新排列，最多 2,048 条，单条不超过 64 KiB，整份编码后上限 4 MiB。`skipped()` 只统计因容量省略的正文。这里不保留工具详情、附件原件和已识别的展开材料，普通文字仍可能含隐私。较早正文不会自动进入模型输入。`earlier_warning()` 表示本机追加曾失败，可能缺页，不要据此重发提问。详见[容量与跨窗口核对](../crates/client/src/desk/conversations/tests/past.rs)。

### 发送前核对接收方与附件

Linux 启用 `native-agent`，使用 `Desk::calendar` 另加 `host`。原有[本机项目的限制](#由人在本机项目中发起提问)仍然适用。调用会阻塞，工作线程负责发送，同一窗口保留同一 `Desk` 的克隆处理输入。只在有人能处理追问时选择交互入口。

| 用途 | 调用 |
|---|---|
| 普通提问，不等待交互追问 | `ask_checked(action, &skills, before)` |
| 前台提问，允许程序追问 | `ask_interactive(action, &skills, before)` |
| 同一轮附带已预览的文件 | `ask_with_attachments(action, &skills, &parts, before)` |

使用 `DeskAction::Ask { prompt, focus }`。没有发送前操作时传 `|_| Ok(())`。SDK 在 `before` 前后核对原窗口、工作区、身份、范围、会话、所选工作、程序、模型、服务及项目，并重新检查权限和发送内容。即使模型同名，改用另一个临时地址或重选同一项目也要重新核对。切换接收方时丢弃旧的追问和用量显示。不要记录地址、票据或私人正文。

- 先用 `check_attachments(&parts)` 预检。非空附件要求 `agent_access()` 的 `send` 和 `focus` 均允许，即使本次不附上所选工作也一样。项目选取器用 `project_picker_root()` 打开已核对的目录，调用方须把文件查找限制在这个目录内，选择变化后释放句柄。
- 每轮最多四份。`TurnAttachment::text(name, body)` 接收无路径的文件名和非空 UTF-8 正文。正文合计最多 48 KiB，连同提问、技能和工作内容编码后仍须满足 64 KiB 上限。
- `TurnAttachment::png(raw)` 只接收静态 PNG，每张原图最多 8 MiB，单边最多 8,192 像素且不超过 1,200 万像素。SDK 重编码像素并去除原图元数据，图片合计最多 5 MiB。用 `as_text()` 或 `as_png()` 预览实际发送内容。图片仅走 Codex 或 ACP，ACP 还须在启动时明确支持图片。遇到 `ImageUnsupported`，让本人决定移除图片或更换接收方，不能悄悄只发文字。

本机消息只为这些附件记录数量，不能从中重建原件。模型提供方仍可能保留输入，回复也可能引用其中的文字。[附件检查](../crates/client/src/desk/agent/attachments/tests.rs)使用合成样本。

### 回答追问或补充同一轮

以下交互由前台 Codex 提供。其他程序缺少相应回报时，隐藏该操作。追问、补充和工具批准分别处理。

1. 从 `agent_questions()` 取当前整组非秘密问题。按顺序展示，只有 `allow_text()` 为真时才接受自由输入，否则使用选项的 `label`。调用一次 `answer_questions(group.id, Some(answers))`，每个回答最多 4,096 字节，合计最多 16 KiB。传 `None` 拒绝整组。返回 `true` 只表示本机收下了决定。不要填写密码或密钥。工具仍需单独核对 `agent_approval()`。
2. 从 `agent_turn_info()` 取得当前或最近一轮的 `AgentTurnInfo`。只有 `can_steer` 为真时，才把本人输入的非命令正文交给 `steer_agent(info.id, text)`，最多 4,096 字节。返回的编号用来核对 `info.supplement`，不会另开一轮。刷新时同时比对轮次和补充编号。
3. `Supplement::Queued` 和 `Sending` 仍在处理。`Accepted` 表示程序已接受补充，工作是否完成要另查。`Rejected` 表示明确拒绝。`NotSent` 表示尚未发出就结束，`Unconfirmed` 表示已进入发送但没有确定回执。不要自动重发。下一轮启动前保留需要核对的结果。

### 解释耗时、用量和失败

把 `AgentTurnInfo.id` 和本次提问关联起来。新问题在启动前被拒绝时，`agent_turn_info()` 仍可能返回上轮数据。遇到 `QuestionProgress::NotSent` 时，不给新问题记用量。

| 程序报告 | 怎么读 |
|---|---|
| `info.metrics` | `duration_ms` 是整轮耗时。`timed_tools` 表示 `tools` 中有耗时记录的数量，`tool_ms` 只合计这些工具，执行可能重叠。`retries` 只数程序报告的重试提示。`retrying` 为真时等待原轮次 |
| `info.tokens` | `last_input` 已含 `last_cached`。有正数 `window` 时，可用最近输入除以上限估算上下文占比。`last_total` 是末次用量，`total` 是模型会话累计，不能跨轮相加 |
| `info.primary`、`info.secondary` | 帐号限额的 `used_percent` 是已用百分比。按 `minutes` 显示周期，例如 300 分钟对应 5 小时，10,080 分钟对应 7 天。仅在有有效的 `resets_at` 时显示重置时间。缺失项标为未报告，保留明确的零值 |

`metrics.compacted` 表示程序报告了上下文压缩。`metrics.rerouted` 表示程序改用了其他模型。保留用户原选择，实际模型未确认。原模型的窗口和输入读数已失效，等新的用量回报。按模型汇总时分开连接，并将改道的轮次单列。上述数字不能用于推算费用。

若遇到 `AgentProcessExit::Project` 或 `Restricted`，只说明相应程序提前关闭了通信。用发起提问的工作线程上的 `question_progress()` 区分未发出、结果未知和已收到回复。结果未知时先查原程序历史、工具影响和工作区回执。`Received` 后即使发布草案失败，仍要单独检查 `question_reply()`。中断记录 `interrupted_prompt()` 可能含私人材料，只供核对，不自动填回输入框。参见[轮次隔离测试](../crates/client/src/desk/agent/control/proof.rs)和[回报测试](../crates/client/src/desk/agent/codex/dialogue_test.rs)。

## 终端、工具和桌面的操作入口

[各端操作对照表](sdk-consumers.md)列出工作区查询、日常提交、计划、授权、历史、Agent、设备偏好与 Markdown 的调用方和可选特性。按钮和快捷键使用 `DeskAction`，真实文本输入继续使用原有解析器。单根 CLI 和 MCP 通过 `workspace` 适配器读写。常规 MCP 工具隐藏指派和执行记录。显式开启的单项执行通道只允许受派成员在指定工作上记录运行、提交结果、停止及核对原请求。服务端为 `workspace show` 和历史页生成同一份公开会话投影 `SessionInfo`，包含 `management` 和 `closed`，不发送 `verifier`。

## 按使用场景启用特性

| 使用场景 | Cargo 特性 | 入口和边界 |
|---|---|---|
| 连接已有服务，读取看板、提交日常操作、查询计划和授权 | 默认 | `Client::session` 创建会话，`Session::in_scope` 选择范围。写入使用准备好的请求与对应回执 |
| 在本机查找工作区和核心程序 | `host` | `host::connect` 只连接已有服务。`host::installed` 核对本地核心。桌面准备目录和按需启动还需 `interactive` |
| 交互终端、桌面或工具 | `interactive` | `DeskAction` 驱动控件，`Desk::complete` 提交完成操作。`model` 提供展示类型。通过 `Session::workspace()` 使用完整工作区接口，MCP 使用 `ToolSession` |
| 人选择本机项目或受限连接 | `native-agent` | 启用 `interactive` 和 Linux 原生适配器。桌面打开工作区另需 `host`，直接模式由原程序读取用户配置 |
| 在 Linux 上读取 msgvault | `msgvault` | 启用 `interactive` 和按来源配置的邮件读取，保留原始对象身份 |
| 接入 Linux 资料服务 | `vault-service` | 启用 `interactive`，用 `Desk::sources` 选择来源，按目录、正文、引用和 Agent 用途分别授权 |
| 连接 Linux Markdown 服务 | `markdown` | `daemon_client::markdown` 与 `runtime` 提供具名操作，`calendar_format` 负责显示 |
| 核心 CLI 的独占本地执行 | `terminal` | 仅 CLI 可以在首次确认无监听者时选择宿主回调。具名票据、在线失败和未知结果均不会切换执行器 |

在线 Markdown 的 `daily`、`WorkspacePaths`、`DailyQuery` 和 `DailyResult` 可以从 `mcbtodo_client::daemon_client::markdown` 一起导入。所有 SDK 特性都排除核心存储。

[默认依赖](../crates/client/Cargo.toml)通过协议间接包含 `mcbtodo-workflow`、`mcbtodo-ports` 和平台适配。默认路径不引入应用层、工作区 SQLite 存储、执行器、终端和 GUI。[Desktop 清单](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/Cargo.toml)选择 `host,interactive,native-agent,markdown,msgvault`，默认特性 `vault-sources` 启用 `vault-service`。

### 选择外部资料

`Vault::operations()` 报告目录、正文、日常编辑和核对等操作是否可用。`Denied` 表示缺少授权，`Unsupported` 表示来源不支持该操作。发现失败时不要沿用旧结论。失去访问权后丢弃旧内容。检查目录页的 `omitted` 和 `next`，保留原始来源。日常编辑从明确选择的 `workspace_cursor` 开始，保留预览时的请求。不能再发布时仍可能允许查回执。

- Linux 回环 HTTP 适配器 `vault::msgvault::MsgVault::connect` 使用受托令牌、来源类型和编号。仅连接可信本机监听者，不传库主密钥。只使用 GET，禁用代理与重定向。单次请求 10 秒，响应至多 8 MiB。搜索需 `search.read`，正文需 `message.read`。无来源消息编号的条目无法可靠重开。每次请求单独观察，切换或重连后重新选择。它没有持久 Vault 身份，`identity` 和 `resolve` 返回 `ClientError::Incompatible`。
- 使用资源协议 v1 时，`vault::Service::connect` 接收私有票据的绝对路径。`Desk::sources` 第一项是当前工作区，配置的外部来源用 `Source::open` 连接。解析引用先核对 `Vault::identity` 的根与世代。`resource.pinned(reviewed_text)` 固定的是审阅过的表示。对引用有读取权，不意味着能读到目标。转交给 Agent 前还要复核来源、工作区、用户、会话和范围。见[引用和用途授权](vault-sources.md)。

## 验证与切换

### 已有客户端升级

1. 先核对未决请求，备份个人数据，按[升级和回退](release-0.12.md#升级和回退)停止旧进程。IPC 12 进程不能与 IPC 13 混用。0.11.0 的正常 SQLite 库无需转换。切换服务见[本机服务](../deploy/systemd/README.md)。
2. 重新编译自己的客户端。升级自 SDK 0.10 时，用 `Grant::subject()` 和 `GrantReview::subject()` 区分个人与团队授权，单独处理 `Citations` 权限。名册变化能改变同一份团队授权覆盖的人员，已有指派不会随之转交。保留界面当时的 `ScopeAccess`，用 `Desk::team_access_at`、`grant_team_at` 和 `edit_team_at` 按原版本提交。冲突后刷新并再次确认。
3. **仅在确需转换旧库或恢复备份时**，Linux、macOS 和 Windows 可用 `desk::workspace::Migration::plan` 预览来源、`destination()` 和可选的未加密冷备份 `backup()`。Windows 需本机 NTFS。首次确认后调用 `prepare`，核对 `Prepared::review` 中的根、游标、库主、授权和失效票据。再次确认后才调用 `Prepared::connect`。连接失败时保留已准备的副本。目标路径被占用或默认工作区已变化时重新核对选择。保留离线原件和新提交，见[升级与恢复](migration.md)。

### 从源码验证

如果在相邻应用中联调，按[本地开发布局](../CONTRIBUTING.md#在本地运行)改用 `mcbtodo-client = { path = "../mcbtodo/crates/client", version = "=0.17.0" }`。正式应用使用发布版本及对应注册表锁。跨仓检查见[依赖维护](dependency-maintenance.md#desktop-gui-dependencies)。

在 mcbtodo 仓库根目录使用 stable Rust。先检查文档示例与默认依赖，再运行 Linux 真实服务演练。

```bash
cargo test --locked -p mcbtodo-client --doc
cargo test --locked -p mcbtodo-client --test sdk_daily
cargo tree --locked --manifest-path examples/sdk-daily/Cargo.toml -e normal
cargo tree --locked --manifest-path examples/sdk-daily/Cargo.toml -e features
cargo xtask smoke sdk
```

默认树应不含 `mcbtodo-storage-sqlite`、`mcbtodo-application` 或界面框架。最后一条在临时目录启动真实服务，运行[跨进程用例](../examples/sdk-daily/tests/roundtrip.rs)。看到 `SDK journey passed` 后，确认丢失写回复的场景也已运行。单独执行示例的 `cargo test` 会跳过需要专门环境的用例。

| 需要进一步验证 | 入口和预期 |
|---|---|
| IPC 契约与重启 | Linux 运行 `cargo test --locked -p mcbtodo --test workspace_ipc`。[协议测试](../apps/mcbtodo/tests/workspace_ipc.rs)验证不匹配时拒绝写入，重启后能按原请求核对 |
| 桌面宿主接入 | 在没有同名托管服务的测试环境将 `MCB_RUNTIME_DIR` 指向配套核心所在目录，清除 `MCB_SESSION` 和 `MCB_VAULT`。运行 `cargo test --locked -p mcbtodo-client --all-features --test desktop_host -- --ignored --test-threads=1`。[宿主测试](../crates/client/tests/desktop_host.rs)验证临时库多窗口、排期、撤回与重开，不启动 GPUI 窗口 |
| 应用与服务职责 | [架构与边界](architecture.md)解释服务端如何核对权限和提交。[各端对照](sdk-consumers.md)列出桌面、终端、MCP 与核心本机适配器的职责 |
