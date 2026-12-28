# 存储、恢复与离线交换

<a name="storage-recovery-and-sync-model"></a>

先判断要恢复的对象。误改文档、批次中断、换设备和给另一份 Vault 传几条记录需要不同的工具。使用步骤见[迁移与恢复](migration.md)和[导出与交换](exchange.md)。本文按 [0.7.4](release-0.7.4.md) 说明， [0.3.1](release-0.3.md) 有不同的 SQLite 契约和恢复边界。

## 数据放在哪里

[单根 SQLite 工作区](workspace-root.md)可在空的默认路径或指定目录用 `mcbtodo workspace init NAME` 建立，日常命令可连接[常驻服务](workspace-resident.md)。

| 单根中的位置 | 持有的事实 | 恢复边界 |
| --- | --- | --- |
| `.mcb/manifest.toml` 与 `workspace.sqlite3` | 根身份和契约，业务当前行、历史、授权、计划和请求回执 | SQLite 在一个事务中决定结果。已提交页面可能还在 WAL，允许 SQLite 在正常检查点后清理日志 |
| `.mcb/confirmed` | 最近确认的决议位置和链摘要，含不改变业务游标的请求 | 检查 SQLite 重开后能否证明已确认的历史仍在。此文件无法重建丢失的提交 |
| `.mcb/objects/sha256/` | 独立文档及资源修订的字节 | 根据当前和历史引用验证。恢复全部已引用内容，忽略未引用的内容对象与暂存残留 |
| 根下 `.mcb/` 以外 | 未接纳的正文、草稿、用户自存文件及目录 | 备份按相对路径单独登记。恢复不将这些文件解析为命令、提交或授权 |

启动时遇到疑似回退，先停写并保全原件，再核对[已确认的决议](workspace-commit.md#怎样判断是否丢失提交)。需要换机时用[单根恢复流程](migration.md#单根-sqlite-换机演练)。当前暂不支持两个 SQLite 根间的离线合并。

### Markdown 工作区

下表和后续关于多文档发布、WorkItem 转换、工作流以及离线交换的说明仅适用于 Markdown 库。

| 位置 | 保存的事实 | 维护时注意 |
| --- | --- | --- |
| 默认 `~/.mcbtodo/vault/` 或显式外部 Vault | Markdown 正文与元数据、UUID、引用、时间、状态 | 写前检查原始字节的 SHA-256。同名文件或相同修改时间都不能取代修订 |
| Vault 内 `.mcbtodo-events.sqlite3` | 完成意图、已提交事件、设备来源及投递信息 | 与原库一起保留，包括可能需要的回滚日志。旧日志先[离线预览和升级](exchange.md#离线升级-markdown-完成日志)，不要手工改日志模式 |
| Vault 内 `.mcbtodo-vault.json` | 显式初始化的库身份 | 本地使用可以缺省。只读导出要求存在该文件 |
| `~/.mcbtodo/state/` | `focus.sqlite3`、`workflow.sqlite3`、`workflows/revisions/`、`proposals/` | 定时状态、运行记录、审批、授权与发布版本不能从 Markdown 推回 |
| 同一状态目录的 `day-plans/` 与 `daily-undo/` | 日计划、发布核对记录与单项撤回依据 | 备份选取默认库下可验证的记录，恢复时按目标路径重新定位 |
| `~/.config/mcbtodo/` | 主配置、Agent 策略、Codex 参数、键位和保存的视图 | 按配置文件分别处理，详见下方备份范围 |
| `~/.mcbtodo/cache/parsed/` | 可重建的解析结果 | 内容可读，须按个人数据保管。校验密钥单独存放，详见[变化捕获](vault-capture.md) |

<a name="transactions-and-compatibility"></a>

## 发布、事务与中断恢复

**先读后改。** [Vault 写入器](../crates/vault/src/persistence.rs)持协作锁复查候选文档。独立编辑器可能绕开锁。开启 [`--managed-writes`](vault-capture.md) 前要确保所有写入都经过同一个 Daemon。

| 出现中断的操作 | 持久化决定和恢复办法 |
| --- | --- |
| 携带证据的专用单项完成 | [事件库](../crates/storage-sqlite/src/completion_journal.rs)登记意图，替换 Markdown 后确认事件。恢复对照修改前后的摘要，无法判定时保持冲突 |
| 多文档计划、`done`、`done --stdin` | 共享[业务提交决议](vault-commit.md)。停止其他写入，在原库运行 `mcbtodo vault recover-plan`。完成操作还核对事件库身份、顺序、游标与已提交后缀。详见[批量完成](done-batch.md) |
| 日计划采纳或整批撤回 | [私有计划目录](../crates/vault/src/persistence/plan/day/catalogue.rs)记录正在发布的操作。先解决 Vault 未完成的发布，再按[计划指南](day-plans.md)核对计划状态。预览过期时重新审查 |
| 原生 WorkItem 批改、移动 | [批次接口](../crates/vault/src/persistence/work_item_batch.rs)返回逐项状态。保留结果，重读已发布项后再决定余下操作。不要套用日计划的整批撤回语义 |
| 旧文档迁移 | 使用本次迁移的事务 UUID 和 `migration-recover`，见下文。保留原件与暂存数据 |
| Workflow 外部调用 | 先查运行状态和尝试身份。`outcome_unknown` 需要人工核实外部结果。[Agent 适配器](agent-adapter.md)说明为何不能自动重放 |

协作读者在[稳定读取边界](../crates/vault/src/projection.rs)检查锁及未完成的发布。0.2.3 会在读取结束时主动释放读锁，避免子进程继承描述符后拖住写入。多文件发布期间，外部编辑器仍可能看见部分替换。

<a name="workitem-migration-preview"></a>

## 两类 WorkItem 迁移预览

`vault work-item` 下有两种预览，报告名相近，**只有第二种能作为正式迁移输入**。

| 目的 | 命令与报告 | 使用限制 |
| --- | --- | --- |
| 评估整库切换 | [`migration-preview --json`](../crates/vault/src/migration_preview.rs) 输出 `mcbtodo.work-item-migration-preview/v2` | 检查 `blocked`、`blockers`、周期模板、实例、历史目标和引用。用 `migration-rehearsal --json` 在隔离目录验证切换与回退 |
| 审阅选定对象的真实转换 | [`reviewed-migration-preview --json`](../crates/vault/src/reviewed_migration_preview.rs) 输出 `mcbtodo.work-item-migration-preview/v1` | 保留完整报告和原始修订。实际转换会阻止无法保真的周期、未知字段和未解决的引用。报告版本与目标 `work-item/v2` 是两件事 |

在停止写入的副本上先运行 `mcbtodo --vault "$vault" vault coverage --json`，确认文件覆盖。需要设备状态时给演练传入同一次备份的 `--workspace-snapshot`，逐项核对未验证的存储。详见[Markdown 转换演练](vault-markdown.md)和[设备状态回归](../apps/mcbtodo/tests/workspace_rehearsal.rs)。

<a name="explicit-workitem-migration"></a>

## 正式迁移的检查范围

正式转换需要 Unix 工作区锁。操作前停 Daemon 和外部写入，保留备份。按[迁移指南](migration.md#按-uuid-迁移选中的文档)准备同一构建和时区生成的完整审阅计划。确认和恢复遵循同一组检查。

1. [迁移入口](../apps/mcbtodo/src/migration_cli.rs)按 Daemon 状态、提案队列、Vault 的顺序取锁。[发布实现](../crates/vault/src/migration.rs)重算完整报告并比较原始修订、候选项和目标路径。报告过期时重新生成，不能删掉问题行。
2. 迁移会使旧格式的子项或后继失去引用目标时，要在同一批中选中相关对象。已提交的完成事件保留原 UUID 和原始修订。未决意图会阻塞处理。新的候选库仍须通过全局 UUID、项目、父链和依赖校验。
3. 检查绑定该库的相关提案。对默认库，核对[专注与工作流历史](../crates/storage-sqlite/src/workspace_snapshot.rs)。只有已完成、发布版本和成功步骤证据均可核验的对象才可能保留相应绑定与证据。显式外部 Vault 无法验证这两项，须回到所属工作区。
4. 中断后保留事务 UUID 和 `.mcbtodo-work-item-migrations/`。按[恢复步骤](migration.md#中断后选择一个方向)选择继续或回退。目标被其他程序修改时保留冲突现场，不能直接覆盖。

<a name="published-workflow-compatibility"></a>

## 已发布工作流的加载检查

[发布加载器](../crates/workflow/src/publication.rs)先验原始快照的 SHA-256，再检查编译语义与 Action 契约。当前实现用 `mcbtodo.workflow-revision/v1` 封装原始内建动作，用 `mcbtodo.workflow-revision/v2` 封装带显式版本的动作。仅 `task.create` 和 `report.create` 可以省略版本，省略时固定为 1。混合图会记录所有动作的版本。相同输入再次发布要得到相同的摘要，已有的绑定和审批才能继续核对。独立的[只读类型化查询](../crates/application/src/workflow_v2.rs)提供 `work.query@1`，其版本号与快照格式分开。

`task.create@2` 通过意图与回执核对单个逻辑创建操作。重启后新尝试须验证 Vault 中的证据，旧尝试不能继续推进运行。可从[历史运行夹具](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-history/README.md)、[Action 契约](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-action-registry/README.md)和[副作用回执](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-effect-receipts/README.md)复查。

<a name="saved-views-configuration"></a>

## 保存的视图配置

`~/.config/mcbtodo/saved-views.toml` 保存可重复使用的查询定义。修改时检查原配置，读取时仍按当前 Vault、查询时钟和时区求值。字段与限制见[保存的视图](workitem-query.md#saved-views)。

<a name="backup-versus-multi-device-exchange"></a>

## 工作区备份的范围

[备份演练](migration.md#先做一次可恢复的备份)要求停 Daemon，把结果恢复到新目录。`mcbtodo backup` 按选中的工作区创建目录。`backup --verify` 和 `restore` 只接受一种受支持的清单，缺失、损坏、混入其他格式均拒绝。备份存放明文，目录与内容应由使用者私有。

### 单根 SQLite 备份

[备份实现](../crates/vault/src/workspace/portable.rs)在独占同一根时读取一份独立数据库快照，按历史修订去重保存正文。验证和恢复只打开私有临时副本，不把原包作为可写根。

| 包内位置 | 检查内容 |
| --- | --- |
| `mcbtodo-workspace.json` | 当前契约、`cursor`、决议摘要 `seal`、数据库长度与摘要、资源计数、工作文件清单摘要。相同业务游标仍可能有不同的 `seal` |
| `workspace.sqlite3` | 包括原始回执、事件与授权历史。快照已包含捕获时提交的 WAL 页面，可独立核验，无配套日志文件 |
| `objects/sha256/` | 所有引用的不可变内容。多个修订共享一份字节时，清单的 `revisions` 和 `objects` 可以不同 |
| `files/` 与 `files.jsonl` | 控制目录外的工作文件和空目录。逐份核验相对路径、大小、摘要及目录集合。恢复用私有权限，不继承原文件的执行权限 |

设备配置、登录凭据、套接字、缓存和其他工作区都不从设备目录收集。请把票据和密钥放在根外，普通用户文件可能包含敏感信息。检测到独立会话票据、链接、跨设备目录、特殊文件、嵌套工作区或无法解释的控制文件时，备份停止。目录复查可检测一部分并发修改，不能冻结外部编辑器。

安装时重新建立确认记录，保留 User 和原始历史，同时关闭原会话、撤销普通授权、保留根管理授权、切换世代。恢复不会自动切换服务、重启原设备任务或转让跨机写入权。[跨机回归](../apps/mcbtodo/tests/workspace_root/transfer.rs)覆盖两次恢复、新提交、切换前的回执、草稿和过期审批。

### Markdown 备份

| 去向 | 内容与原因 |
| --- | --- |
| 跟工作一起走 | 默认 Vault 的内容、附件、已有库身份、完成事件及原设备来源，默认库提案，专注与工作流数据库的独立快照，已发布版本、运行历史和产物。保留执行记录才能核对重试 |
| 转换后恢复 | [日计划与撤回](../crates/vault/src/persistence/daily_state.rs)按最终规范路径重新定位。计划保留排序和原文，刷新确认凭据。包括列表最近 50 项以外的记录。单项撤回仍须匹配目标修改后的摘要。旧撤回格式仅按路径分库，无法证明同一路径从未换过库 |
| 保留偏好 | `config.toml`、`keymap.toml`、`saved-views.toml`。带走查询定义，按当前时间、时区和库重新求值。主配置中的工作槽数也会保留，新机按需调整 |
| 仅供审阅 | `agents.toml` 和 `codex.toml` 经过校验后保留字节，恢复到私有 `~/.mcbtodo/state/restore-review/`。再次备份时优先取当前同名配置，缺失时取审阅副本。恢复自动化不会激活这两个文件 |
| 在设备上重新建立 | 工作流脚本授权在备份与恢复时都从副本清除。安装身份、缓存和密钥、锁、socket、最后视图不迁移。另行安装外部提供方、凭据和服务。显式外部库及其私有历史要另存 |

[捕获与安装](../apps/mcbtodo/src/backup.rs)使用 `mcbtodo-backup-v2.json` 和 `data/`。清单核对目录与文件 SHA-256，无法防止同时替换清单和内容。检查[工作流快照](../crates/storage-sqlite/src/workspace_snapshot.rs)时还核对运行、调度、规则、所需发布版本和产物摘要。恢复先暂停工作流推进、触发器、提醒和桌面投递，保留日常读写及历史查询。见[回归场景](../apps/mcbtodo/src/backup_tests.rs)。

默认根可以是指向独立目录的符号链接，恢复后得到实际目录。内容树内的符号链接以及默认库和配置、状态、缓存目录互相包含都会被拒绝。协作锁无法冻结外部编辑器。一个备份对应一份默认工作区，不能合并两台机器上分别产生的变化。

<a name="manual-completion-import"></a>

## 手动导入完成事件

[手动事件交换](exchange.md#手动交换完成事件)使用 `mcbtodo vault completion-events --after 0 --logical` 生成[逻辑事件](../crates/application/src/completion_export.rs)。每页最多 64 项。用来源日志的最后处理序号续页。省略 `--logical` 的普通分页记录和省略 `--after` 的整表输出都不能直接交给导入命令。

导入要求可信来源和目标库中完全对应的完成前文档。导入器逐行提交，保留原事件 UUID 和设备来源，在目标日志分配新序号。重复的相同事件可重试，内容不同的同 UUID 会拒绝。导入不会触发本地工作流。

<a name="offline-logical-workitem-exchange"></a>

## 离线交换原生 WorkItem

[逻辑交换](../crates/vault/src/logical_sync.rs)一次传 1 至 128 项原生 WorkItem，编码后最多 8 MiB。显式选择所有父项和前置项，目标库需已有对应 Project。带 Workflow 绑定或证据的工作项不在支持范围。正文也在包内，传递前检查敏感内容。

[离线交换步骤](exchange.md#离线交换原生-workitem)要求显式选择并预览。首次传输的空基线仅允许创建。更新已有对象时用 `--base` 提供上次交换包的期望修订。目的端已经处在目标修订时无需写入。预览被阻塞时不提供确认摘要。

确认绑定包、目的库、时区和关联 Project 修订。写入器在锁内重新核对，准备新目录后一次交换。中断时如果目录已经更换但根目录尚未同步，先重读，再用同一包和确认摘要重试。详见[中断测试](../apps/mcbtodo/tests/logical_sync.rs)。

<a name="read-only-projection-snapshots"></a>

## 只读投影快照

[投影契约](contracts/mcbtodo-projection-v1.md)只供只读消费者使用。导出要求显式库身份，遇到无法表达的记录会失败。选择路径见[Meros 集成](meros-integration.md)。历史设计、当时的加载清单和长期协作方向保留在[原存储与同步记录](archive/storage-and-sync.md)。

<a name="complete-reads-and-migration-preview"></a><a name="planning-edits-and-publication"></a><a name="private-proposal-queue"></a><a name="workflow-runtime-stores"></a>

[按原章节标题查阅历史全文](archive/storage-and-sync.md) · [工程历史目录](archive/README.md)
