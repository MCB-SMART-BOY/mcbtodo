# mcbtodo 反直觉案例索引

按产品、模型、操作、存储、Meros、客户端、自动化、验收查找。每条用一个容易误判的问题定位原文。以 `fb6cd03` 为阅读基线；行为变化时复核链接中的实现和测试。**单根**指本地 SQLite 工作区，**Markdown** 指原有文件路径。标注「目标」「草案」「历史」的例子不表示功能已交付。

## 1. 产品与入口

- **01 · 设计书里说“已采纳”，就可以拿来写使用说明？** 例如 CLI 评估讨论了稳定短号，但单根日常写入按 UUID 或范围内唯一精确标题选目标。Vault 标准与工程架构已批准，后者仍含后续阶段；RBIC、MAS 仍是草案。先查[文档分工](../../docs/README.md)、[CLI 评估](../../docs/cli-review.md)、[单根手册](../../docs/workspace-resident.md)与[标准登记表](../../docs/standards/README.md)。
- **02 · `mcbtodo init` 会建好单根库？** 它准备默认配置和目录。`mcbtodo workspace init 名称` 才在空位置建单根。原有 Markdown 库不会自动转换，旧备份、提醒和工作流也不能直接套用。[空库示例](../../examples/README.md) · [命令分流](../../apps/mcbtodo/src/lib.rs) · [旧备份碰到单根的测试](../../apps/mcbtodo/tests/workspace_root.rs)
- **03 · 两种 `today` 只差输出格式？** Markdown 中一项工作只有今天的时间块，没有今天的截止日或原生计划开始日：`mcbtodo today` 能看到这个时段，`mcbtodo query --preset today` 不会仅凭它选中工作。`--as-of` 固定判断时钟，读取的仍是当前文件。[查询手册](../../docs/workitem-query.md) · [预设条件](../../crates/application/src/work_query.rs)
- **04 · 看见日历冲突就意味着无法保存？** Markdown 日常 `schedule --preview` 不占位，实际保存重新算冲突，有重叠也能保存。首尾相接不重叠。截止日不占忙碌时间，排进日历也不能解除依赖。[首次排期](../../docs/daily-loop.md) · [冲突与跨日回归](../../crates/application/tests/daily_edit.rs)

## 2. 业务模型

- **05 · 所有 Scope 关系都要查环？** 单根的 `home` 必须构成树，显式收录却允许 A 收录 B、B 收录 A，甚至 A 收录自己。[领域回归](../../crates/domain/src/workspace/tests.rs)直接构造了三条边。[RBIC-2000 草案](../../docs/standards/rbic-2000-scope.md)禁止的是计算表达式的引用环，不能套到 [Vault 成员](../../docs/vault-standard.md)上。
- **06 · 清单里能看到三项工作，迁走清单就会带走三项？** 按 [Vault 目标契约](../../docs/vault-standard.md)，三项若都归其他 Scope，可能移走零项工作。先沿 `home` 确定归属子树，再核对双向引用。单根现有 `collect` / `remove` 只改收录，`workspace move` 改归属，日常 `move` 改时段。[当前操作](../../docs/workspace-root.md) · [单根日常入口](../../docs/workspace-resident.md)
- **07 · 跨项目依赖和跨库依赖是一回事？** 同根兄弟 Scope 可以有硬前置。两个独立根各加一条反向依赖，本地都无环，合起来却互锁。[目标契约](../../docs/vault-standard.md)要求实时硬前置由同一方裁决。固定报告只证明当时的结果，不能随对方重开而实时阻塞。[单根示例](../../examples/README.md)
- **08 · 昨日未完成和未排期互斥？** 时段恰好在今天零点结束，最后占用的瞬间仍属昨天。若没有后续安排，今天同一行可同时标 `yesterday`、`unscheduled`，还可能 `overdue`。反过来，今天早上已结束的时段仍算今天有安排。[跨日判定](../../docs/resume.md) · [单根视图](../../crates/application/src/workspace/views.rs) · [Markdown 回归](../../crates/application/tests/daily_edit.rs)
- **09 · 重开前置总能保留已完成的后继？** B 依赖 A，二者都已完成。[Markdown 日常规则](../../docs/resume.md)保留 B 的完成状态；单根拒绝单独重开 A。若在一个重开动作里同时指定 A、B，则先重开 B，再重开 A。[单根规则](../../crates/domain/src/workspace/daily.rs) · [逆序回归](../../crates/domain/src/workspace/tests.rs)

## 3. 从命令到业务决定

- **10 · `done --ids` 等价于完成后跑一次 `next`？** A → B → C，另有早就就绪的 D。Markdown 批量输入 B、A、B，回执 `items` 按首次输入列 B、A，事件按依赖顺序记 A、B，`unlocked` 只有 C。B 已在批内完成，D 并非本次解锁。[完成管道](../../docs/complete-pipelines.md) · [批量规则](../../docs/done-batch.md) · [跨进程断言](../../xtask/src/journeys/daily.rs) · [单根操作](../../docs/workspace-resident.md)
- **11 · 两个 `--revision` 都只检查目标工作？** Markdown 日常编辑绑定所见文档修订；单根日常命令比对 `show --json` 的 `cursor.digest`。即使只改了另一项，旧单根请求也可能过期。资源 `put` 又要求该资源的修订 ID。[Markdown 写入](../../docs/daily-loop.md) · [单根解析](../../apps/mcbtodo/src/daily/workspace.rs) · [资源修订](../../docs/workspace-root.md)
- **12 · 服务连不上和连上后没收到答复都能本地补写？** 单根允许离线的所有者命令在没有监听者时可独占执行。连接已被接纳后断流，服务可能已经提交。结果未知时保留原请求，按请求 ID 查回执，不能另造一次操作。[常驻服务](../../docs/workspace-resident.md) · [断流不回退测试](../../apps/mcbtodo/tests/workspace_root.rs)
- **13 · 撤回后重发原请求能再完成一次？** 单根用**提交 ID** 撤回整批完成，追加反向事件。按原**请求 ID** 重试同一请求，仍会拿到原成功回执，工作保持待办。看当前状态用 `show`，再次完成须新请求。Markdown 批量完成不提供这种跨请求回执。[可复现步骤](../../docs/workspace-root.md) · [Markdown 边界](../../docs/done-batch.md)
- **14 · 计划少选一行只会更安全？** 原有 A → B，整批先删旧边、再加 B → A，最终图无环。只采纳新增那行反而成环。部分采纳要重算整批差异并重新确认，不能截取旧批准结果。[计划手册](../../docs/day-plans.md) · [单根计划校验](../../crates/application/src/workspace/plans.rs)

## 4. 持久化与恢复

- **15 · 游标没动，说明没有新的持久记录？** 单根对已经完成的 A 再发一个新完成请求，会保存 `commit: null` 的回执，业务序号不变。即使随后撤回 A，这个无变化请求的重试仍须返回原决定。备份、封写和交接只对比业务游标会漏掉它。[提交约定](../../docs/workspace-commit.md) · [回归](../../crates/vault/tests/workspace.rs)
- **16 · 单根数据库做完检查点，WAL 就能删？** 此处协议要求打开前存在有效的 WAL 文件头，防止 SQLite 自建空日志后露出旧状态。缺失时保留现场，不能手建空文件。即使整套文件能自洽重放，也要有独立留存的头或回执才能识别整库回退。[恢复边界](../../docs/workspace-commit.md) · [缺少 WAL 的测试](../../crates/vault/tests/workspace.rs)
- **17 · 最新正文可读，旧资源就可以清掉？** 单根的两个文档可共享相同字节而保留不同身份和修订。重开还会核对历史修订引用的内容，旧正文缺失也能阻止打开。反过来，暂存字节已经落盘不证明业务提交成功。[资源提交](../../docs/workspace-commit.md) · [历史字节](../../crates/vault/tests/workspace.rs) · [中断回归](../../crates/vault/src/workspace/tests.rs)
- **18 · Markdown 的“批量”都能整批恢复？** 工作项批量整理先整批预检，再逐项发布，中途失败会保留先前成功项。多文件日计划和批量完成则有待恢复决议，协作读者不会接受半批，外部编辑器仍可能看到中间文件组合。[逐项回执](../../docs/workitem-query.md) · [多文件发布](../../docs/vault-plans.md)
- **19 · `recover-plan` 返回 `recovered: false`，原操作就没发生？** 只说明此刻没有待处理的 Markdown 决议。可能已经发布并清除决议，只丢了应答。先核对原文、事件和计划；若出现既非前像也非后像的第三版，保留现场，不能删决议强行解锁。[恢复步骤](../../docs/recovery-daily.md) · [恢复实现](../../crates/vault/src/persistence/plan/publication.rs)
- **20 · `--managed-writes` 会阻止外部编辑？** 它让 Markdown 服务在连续监听可信时减少预检，不能拦截编辑器。目录时间看不到所有原地覆盖，只看旧路径又会漏新增文件。监听失去连续性要完整核对，缓存命中也不能省掉重启时的正文核验。[捕获策略](../../docs/vault-capture.md) · [同长度同时间覆盖测试](../../crates/vault/tests/watch.rs)
- **21 · Markdown 备份能恢复运行历史，就能恢复执行权？** 脚本授权从备份副本清除，`agents.toml`、`codex.toml` 放进 `restore-review/` 供审阅。恢复后自动化先暂停，恢复自动化也不激活这两份文件。再次换机仍要独立授权。[备份范围](../../docs/storage-and-sync.md) · [两次恢复回归](../../apps/mcbtodo/src/backup_tests.rs)
- **22 · `migration-preview` 退出码为 0 就能切换到单根？** 生成报告即可返回 0，仍要查 `blocked` 和设备侧待核项。`migration-rehearsal` 在临时副本演练 Markdown 之间的转换和回退，不生成 SQLite 根。连名为 `unmappable-recurrence` 的旧样本现在也应允许映射，判定看断言。[迁移手册](../../docs/migration.md) · [样本说明](../../tests/fixtures/workitem-phase1/conflicts/unmappable-recurrence/README.md) · [实际断言](../../crates/application/tests/workspace_contracts.rs)

## 5. Meros 与查询更新

- **23 · 依赖图箭头能原样当作存储方向？** B 依赖 A，执行顺序画 A → B，Markdown 实时图适配器记录的声明却是 B 引用 A。直接边和经中间点可达不是同一事实，删除直接边后仍可能存在路径。[图映射](../../docs/meros-integration.md) · [适配器](../../crates/meros-adapter/src/live.rs)
- **24 · `blocked` 没变就能复用 `why`？** B 等 A 和 X，完成 A 后 B 仍受阻，原因却只剩 X。只对比图上的布尔值会漏掉错误；要同时核对直接前置清单和就绪列表。[多视图更新](../../docs/vault-views.md) · [仍受阻的回归](../../crates/application/tests/concurrent_views.rs)
- **25 · Runtime 或投影报错就表示写入失败？** 队满拒收与接纳后丢答复不同。Markdown 已发布而 `projection_updated=false` 时应重建视图，不能重写原文。单根也由 SQLite 决议确认结果，Meros 票据不承担持久恢复。[Runtime 故障语义](../../docs/meros-runtime.md) · [Daemon](../../docs/daemon-submission.md) · [单根读者失败回归](../../crates/application/src/workspace/tests.rs)
- **26 · 变化页的 `head` 就是读者进度？** 单根同一项改名 65 次，当前视图可合并成一次最终值，审计却要逐笔保留。内存窗口未命中会查持久历史。分页时把读者结果和最后处理成功的 `batches[i].cursor` 一起保存，直接存 `head` 会跳过未读页。[两种追赶](../../docs/workspace-resident.md) · [滞后与中断测试](../../apps/mcbtodo/tests/daemon_workspace_root.rs)
- **27 · 响应里少了一行就能当删除？** 仅在比较同一库的两份已验证完整投影 v1 快照时，消失的外部键才据此生成墓碑。合法空快照与捕获失败不同；分页、局部补丁、越权不可见均不能据此删除原件。不同观察时间也能改变 `snapshot_id`。[投影契约](../../docs/contracts/mcbtodo-projection-v1.md) · [正反样例](../../docs/contracts/vectors/README.md) · [消费者](../../crates/meros-adapter/src/projection.rs)
- **28 · CLI、TUI、GUI 和 MCP 都需要，就该把规则放进 Meros？** 四个入口复用一条 mcbtodo 业务规则仍只算一个领域。提取新通用原语前，找另一个独立领域，例如证据索引，对比最后一份支持被撤回、重复投递、游标缺口的语义与成本。[设计检验](../../docs/mcbtodo-design-principles.md) · [集成边界](../../docs/meros-integration.md) · [依赖检查](../../xtask/tests/dependency_boundary.rs)

## 6. 客户端、会话与权限

- **29 · 单根的根 Scope 就是全库？** 未指定 `--scope` 的所有者 CLI、MCP 可查全库，但计划默认属于根。Shell、TUI、GUI 默认进入根范围，不递归展示所有子范围。跨端比较要显式选同一 Scope 和身份；在概览看见的子范围工作未必能加入根计划。[工作台](../../docs/workspace-desk.md) · [可见性判断](../../crates/domain/src/workspace.rs)
- **30 · 两人进入同一 Scope 就看到相同工作？** 所有者可以看直接归属和直接收录的工作；具名会话仅能访问直接归属的工作。看不见的范围外前置仍会阻塞本项。出现阻塞但缺前置标题时先查身份和范围。[Scope Shell](../../docs/scope-shell.md) · [请求权限](../../crates/application/src/workspace/access.rs) · [视图](../../crates/application/src/workspace/views.rs)
- **31 · 用 `/agent` 换了模型，也换了负责的 User？** 单根 Shell 选的是输入程序。普通消息留在客户端，只有 `/ask` 显式调用；`/ask --focus` 的建议限定当前目标，保存为草稿仍需权限。要独立归责需单独签发 User 会话。输入标签不能证明作者。[身份与输入](../../docs/scope-shell.md) · [撤权时丢弃迟到回复](../../xtask/src/journeys/shell.rs)
- **32 · `whoami` 列出的权利可以合在一起转授？** 单根 `--via` 要求一条有效父授权同时包含 `delegate` 与全部拟授予权利。撤销父授权会切断后代，不能只看子行的 `revoked`；另一条独立授权仍可能有效。重试已成功的写请求也要重新验权。[委托规则](../../docs/scope-shell.md) · [整条父链校验](../../crates/domain/src/workspace/access.rs)
- **33 · 计划草稿不改日程，游标也不会动？** 单根草拟、调整会推进游标，勾选结果也能被另一客户端读到，但此时工作没改、时间未占。切换 Scope 取消待确认动作，退出客户端丢失本地对话，已保存计划仍在。[工作台状态](../../docs/workspace-desk.md) · [共享客户端](../../crates/client/src/desk.rs)
- **34 · 工作区有新提交，计划 `proof` 就一定过期？** 单根草稿首次采纳时重算预览，证明绑定计划版本和相关输入，不绑定全根最新序号。[回归](../../crates/application/src/workspace/tests.rs)覆盖目标未改、另有工作插入重叠时段，旧证明失效，重新审阅后可采纳。**源码推演**：具名会话两次都只见「其他范围已占用」，同一时段换了隐藏工作 ID，证明仍会变，因为它还包含冲突项的 ID 和时段。[预览与提交](../../crates/application/src/workspace/plans.rs) · [计划确认](../../docs/workspace-desk.md)
- **35 · TUI 切了筛选，批改就只影响屏幕上这几行？** Markdown 工作项查询的标记跨筛选保留原修订，隐藏项仍在审阅范围。先看 `marked` 和 `hidden`。`Esc` 取消本次确认但保留标记，`c` 才清空。[批改操作](../../docs/workitem-query.md) · [TUI 选择契约](../../docs/tui-design.md)

## 7. MCP、Agent 与工作流

- **36 · 默认 MCP 完全只读，开放写入才允许起草？** 单根默认连接可以保存新草稿。修订已有草稿、采纳和撤回归 `--allow-plan-decisions`，包括自己起草的计划；`--allow-work-changes` 允许绕过计划直接改工作。具名 User 还需相应授权。`--allow-daily-writes` 属于 Markdown。[MCP 工具表](../../docs/mcp-daily.md) · [连接工具筛选](../../apps/mcbtodo/src/mcp/workspace.rs) · [服务端验权](../../crates/application/src/workspace/access.rs)
- **37 · 批准工作流发布提案就会跑脚本？** Markdown 路径的批准只发布不可变修订。脚本按发布摘要和节点授权，Workflow 调用 Agent 还要匹配能力、修订和提供方。MCP 的入站工具权限不替代这些出站授权。[工作流](../../docs/workflows.md) · [Agent 适配器](../../docs/agent-adapter.md) · [执行检查](../../crates/execution/src/agent.rs)
- **38 · 检查结果 `passed=false` 等于脚本执行失败？** [夜间检查示例](../../examples/workflow/README.md)里，`failed.json` 表示程序正常返回但业务检查未通过，走分析和人工审批；`script-error.json` 才走执行错误分支。模拟从样例读取结果，不证明真实 Agent 或沙箱已运行。
- **39 · 没联系上 Agent 就一定没扣调用次数？** 一次工作流运行的所有 Agent 节点共享 4 次尝试、累计 60 秒。槽位满而未认领、认领事务回滚都不扣；已认领后被授权检查拒绝，即使没联系提供方也计一次。结果落盘前失联还可能占住预留时间。[预算规则](../../docs/agent-adapter.md) · [认领与拒绝测试](../../apps/mcbtodo-daemon/src/agent_budget_tests.rs)
- **40 · `outcome_unknown` 可以统一重跑，或手动改成成功？** `task.create` 显式启用 `action_version: 2` 后才有该动作的本地核对恢复。无法核实时保留未知。`workflow resolve --outcome completed` 只追加审计结论，不改写运行状态、不生成步骤证据、不触发下游。[动作与处置](../../docs/workflows.md) · [中断样本](../../tests/fixtures/workflow-effect-receipts/README.md) · [审计断言](../../crates/storage-sqlite/src/run_store.rs)
- **41 · 把 Markdown 改成已完成，就会触发完成工作流？** `work-unit-completed` 消费注册起点之后的本地完成事件。离线期间产生的新事件可在重启后追上；手改状态、补证据、导入外部完成事件都不触发。禁用规则也不撤销已经排队的运行。[触发规则](../../docs/workflows.md) · [事件导入](../../docs/exchange.md)
- **42 · 提醒收件箱只有一条，桌面就恰好弹过一次？** Markdown 提醒的 `created_at` 是入箱时间。桌面工具不可用时可能没有弹窗；已显示、成功回执还没落盘就崩溃，重启又可能重复投递。排查时分开核对入箱与投递。[通知语义](../../docs/workflows.md) · [去重与重试测试](../../apps/mcbtodo-daemon/src/notification_tests.rs)

## 8. 工程与验收

### 验证的究竟是哪一次操作

- **43 · `pipefail` 能保证清单完整才批量完成？** Markdown 的 `done --stdin` 会读完收到的输入，但上游只输出第一行就失败，这一行本身也可能是合法整批。管道最后报错，工作却已完成。先核对生成程序成功，再审阅并提交同一份文件。[输入边界](../../docs/done-batch.md) · [管道退出与回执](../../docs/complete-pipelines.md)
- **44 · 外部 SQLite 工具只查完整性，对原库就无影响？** 单根库上即使只执行 `PRAGMA integrity_check`，外部默认连接关闭时也可能移除 WAL，导致下一次开库被拒。外部检查用停写后的完整副本。缺 WAL 的防护见第 16 条。[发行说明](../../docs/release-0.3.md) · [拒绝重建空日志的测试](../../crates/vault/tests/workspace.rs)
- **45 · 在相邻目录改了 Meros，重跑 mcbtodo 就能检验改动？** 正式清单锁定 crates.io 的版本与摘要，相邻源码不会参与。核对 `cargo metadata --locked --format-version 1` 中的实际来源。领域层只依赖 `meros-dag`，只有 `meros-adapter` 直接接 `meros` 的 `runtime`。发行验证使用已发布的上游包，不能用另一个目录的提交号解释结果。[依赖维护](../../docs/dependency-maintenance.md) · [边界反例](../../xtask/tests/dependency_boundary.rs)
- **46 · `cargo test --workspace` 通过，就测过桌面？** 桌面在[独立仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 维护锁文件、构建、测试和发行流程。本仓库的 `cargo xtask verify` 和 `cargo xtask ci` 不构建桌面。跨端验证须运行 [桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)。[工程驱动](../../xtask/src/engineering.rs) · [CI](../../.github/workflows/ci.yml) · [桌面演练](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)
- **47 · 同为 0.3.1，各渠道都装了桌面和登录自启？** Arch 的 AUR 包安装五个程序和菜单入口；GitHub Linux 二进制归档和 Cargo 安装提供四个标准程序。源码归档里有 GUI 不等于二进制包里有。安装用户服务单元也不会自动启用登录自启。[发行渠道](../../distro/README.md) · [Arch 配方](../../distro/aur/PKGBUILD) · [用户服务](../../deploy/systemd/README.md)
- **48 · Daemon 套接字能连接就能做日常查询？** 关闭默认特性构建的服务也可能监听。日常演练还会发 `mcbtodo next --ids`。Linux CI 在独立目录测试精简版，再比对标准程序摘要，用原程序跑日常与 MCP。[启动检查](../../xtask/src/journeys/mod.rs) · [构建隔离](../../xtask/src/engineering.rs)
- **49 · 烟测的 `--bin-dir` 是指定这次编译的输出目录？** 显式指定会跳过构建，检查该目录已有的 `mcbtodo`。桌面窗口测试在桌面仓库设置 `MCB_TEST_DESKTOP_BINARY`。摘要能识别受测字节，却不能证明来自当前检出。验收解包产物时另核来源；默认构建按 Cargo 报告的实际路径找程序。[工程手册](../../docs/engineering.md) · [产物选择](../../xtask/src/engineering.rs)
- **50 · 只升级版本，投影样例改一下版本串就行？** 投影 v1 的 `snapshot_id` 包含 `exporter.version`。记录字节不变，快照身份也会变。用新 CLI 固定观察时间重新导出完整样例；合法空样例和故意无效的样例各自验证不同规则。[发布流程](../workflows/release.md) · [快照契约](../../docs/contracts/mcbtodo-projection-v1.md) · [样例与预期](../../docs/contracts/vectors/README.md)
- **51 · 按键响应快，说明刷新也快？** 历史 Linux AArch64、100×30 的 Outline 实验里，查询中按空格到菜单可见的 P95 是 1.605 ms；放行响应到重新看到项目焦点的 P95 是 812.9 ms。计时起止点不同。另两次 Month 查询超限失败，没有重绘样本，不能记成零耗时。[历史基线](../../benchmarks/tui-latency/REPORT.md) · [Month 后续验证](../../benchmarks/calendar-month/REPORT.md)
- **52 · 进程被强杀后能恢复，就证明断电和换机都安全？** 历史 0.2.3 验收与开发版补测有各自的输入。备份、恢复中断是在同机杀进程，单根常驻实验也未模拟硬件失效或跨机复制。先写清库类型、版本和中断点，再引用结果。[验收范围](../../docs/architecture-assessment.md) · [单根实测](../../docs/workspace-resident.md) · [历史导航](../../evidence/README.md)

### 用反例读已批准目标和研究草案

- **53 · 整库换机、拆出子树和恢复旧备份都从原游标继续？** 按 [Vault 目标契约](../../docs/vault-standard.md)，完整连续换机可保留世代和游标；拆出的子 Scope 沿用自身 ID 作新根，却从新世代的基线 0 开始；回到旧备份也须换世代。业务身份相同不能保证旧订阅可续。[工程验收条件](../../docs/vault-architecture.md)
- **54 · 源端失联，目标端只要序号更大就能接管？** 按 [Vault 目标契约](../../docs/vault-standard.md)，两个副本都可能生成看似合法的第 42 笔。允许交接期短暂无写者；持久确认转移后丢应答，只能核对或重发同一交接决定。无法证明旧写者已失效时，只读或独立分叉。[切换评审](../workflows/vault-design.md)
- **55 · 把多笔授权分别合并操作和目标，和取授权并集等价？** [设计反例](../../docs/workspace-decisions.md)：只允许「读 54」「复核 69」，拆成两个操作和两个目标再任意配对，就多出「复核 54」。保留完整授权事实和来源。这是设计风险，当前单根转授的实际约束见第 32 条。
- **56 · 关系上可做、获准、选中和实际发生能共用一个状态？** [研究问题](../../docs/mcbtodo-design-principles.md)：选中后可以撤权，发出后也可能丢回执。要分别回答当时为什么可做、谁准许、谁选择、何种证据表明已发生。现有[授权演练](../../xtask/src/journeys/shell.rs)不能推出通用的外部效果验收已实现。
- **57 · 执行成功且产物摘要正确，验收就通过？** 导出成功的文件可能用了昨天的输入。按 [RBIC-5000 草案](../../docs/standards/rbic-5000-observation.md)，证据要绑定具体判断、输入、执行、产物和验收版本。换了验收条件，旧结论不能直接沿用；证据不足是「未定」，不能径判通过或失败。个人勾选可按契约自述。[意图草案](../../docs/standards/rbic-1100-intent.md) · [设计检验](../../docs/mcbtodo-design-principles.md)
- **58 · 预览时没有一条冲突，就没有需要追踪的依赖？** [研究反例](../../docs/mcbtodo-design-principles.md)：新会议能推翻「上午无冲突」，尽管旧结果里没有它的 ID。复用需要覆盖该查询范围和版本的变化依据；无权、截断、断档都不能据此判断空闲。单根当前重算冲突见第 34 条，通用消费记录仍是研究目标。[观察草案](../../docs/standards/rbic-5000-observation.md) · [复用草案](../../docs/standards/rbic-3200-semantic-reuse.md)
- **59 · Scope 成员能去重，重复操作也能自动合并？** 按 [RBIC-3000 草案](../../docs/standards/rbic-3000-plan.md)，计划里两次同参调用默认有两个逻辑效果身份。两次打开浏览器和重试同一次请求不同。输出没被引用，也可能有必须保留的写入、清理或审计。[优化前提草案](../../docs/standards/rbic-3200-semantic-reuse.md)
- **60 · 有委托预算就能开跑，租约到期就能把设备给下一人？** [RBIC-2200 草案](../../docs/standards/rbic-2200-mandate.md)区分委托范围、实际资源预留和单次尝试的执行许可。若旧尝试是否停止仍未知，时间到不能证明独占设备已释放。只记账也不能承诺硬上限。[隔离草案](../../docs/standards/mas-6000-authority-security.md)
- **61 · 多想一轮总不会更差？** 按 [RBIC-3100 草案](../../docs/standards/rbic-3100-metacomputation.md)，找计划与执行计划共用根预算。为了排得更好而错过时窗也是成本；预期增益不足时停止搜索。规划器不能自己批准候选，回退方案仍要满足当前条件。
- **62 · 优化后没找到违规轨迹，就能宣布等价？** 一个永不启动的实现也能「不出错」。[RBIC-3200 草案](../../docs/standards/rbic-3200-semantic-reuse.md)还要求可实现性与必要的进展。[RBIC-9000 草案](../../docs/standards/rbic-9000-formal-properties.md)把用例、有限范围内未发现反例和实现证明分开；不能把验证计划当成已有证明。
- **63 · 计划能存成 JSON、换客户端接手，就能作为另一个计划的输入？** 单根已有[查询、修订、采纳和撤回](../../crates/domain/src/planning.rs)。引用某一修订生成新候选、保留派生来源与拒绝理由仍是[研究目标](../../docs/mcbtodo-design-principles.md)。例如优化器移动了时段，即使工作 ID 没变，也不能直接沿用原确认。
- **64 · 采用 RBIC 就要先换操作系统、每件事都交给 AI 规划？** [RBIC-0000 草案](../../docs/standards/rbic-0000-foundations.md)用「读一个文本文件」反驳这个想法：满足约束就可直接读，无须建图或遍查设备。[架构宪章草案](../../docs/standards/mas-0000-charter.md)把 CodeFlowOS 定位为独立的底层机制研究，mcbtodo 可以在其他操作系统上实践这些思想。
