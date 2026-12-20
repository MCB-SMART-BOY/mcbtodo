# 使用 Meros Runtime 执行图服务

本页说明 Markdown 路径的图服务。Linux 上的单根 SQLite 工作区见[常驻服务与日常命令](workspace-resident.md)和[空库示例](../examples/README.md)。

<a name="mcbtodo-图服务迁移到-meros-runtime"></a>

[MerosWorkUnitGraph](../crates/application/src/meros_graph.rs)把图、日常索引和组合投影交给一个所有者线程。在 Daemon 内，同一份 Vault 的相关操作依次执行。不同 Vault 可以各自创建实例并行运行。这个分区的排序范围仅限本进程中提交到该实例的作业。

## 在哪里执行

| 需求 | 接口 | 交付方式 |
| --- | --- | --- |
| 一次同步查询 | `query`、`query_profiled`、`views`、`reminders` | 调用者等待所有者处理。`query_profiled` 还返回分段统计 |
| 提交组合视图或日常查询 | `submit_views`、`submit_daily` | 立即尝试入队，返回 `Ticket`。按调用环境使用 `wait()` 或 `await` |
| 单独日历和其他只读投影 | `submit_read` | 同步闭包在所有者线程借用 `WorkspaceRead`，票据交付结果、来源修订、订阅更新和分段统计 |
| 提交并刷新 | `submit_command`、`submit_edit`、`submit_done`、`submit_done_batch` | 在一次作业内执行应用用例并观察提交结果，分开返回业务回执和投影状态 |
| 日常工作台与计划 | `submit_planning` | [日计划处理](../crates/application/src/meros_graph/daily/planning.rs)接收 `PlanRequest`，列表、工作台、草稿、调整、确认和撤回共用入口 |
| 从应用提交底层编辑批次 | `submit_plan` | 传入 `Vec<PlanEdit>` 及视图范围，返回带 `plan` 与 `views` 的 `PublishedPlan`。用户计划中的选择和审批由上面的日计划接口负责 |

`new()` 使用严格预检。`start_live(session)` 使用传入会话。[Daemon 装配](../apps/mcbtodo-daemon/src/runtime.rs)选择本地增量或受管理模式，将主循环的监听器共享给会话，并附加可用的解析缓存与撤回状态。`snapshot()` 单独创建交换快照消费者，输入契约见[Meros 集成](meros-integration.md)。

每个实例可以排队 64 项，另有一项正在执行。`execute` 等待入队和结果，`submit` 在队满时立即拒绝。调用者可能先解析根目录或校验参数，异步提交不保证整段调用都没有同步工作。票据只消费一次，需要多个读者时分发已经取得的 `Arc`。同一个所有者线程不能递归调用本分区。

## 一次读取如何推进其他消费者

1. [Daemon](../apps/mcbtodo-daemon/src/runtime/views/daily.rs)提交核对模式、已发布的来源修订 `published` 和活动窗口的范围与基线 `active`。`submit_daily` 复用 `submit_read`。工作台走 `submit_planning`，共用相同会话和日常索引。
2. 作业轮到执行时，所有者在本次 `VaultObservation` 上计算结果。`read.vault()` 提供已验证的文档，`read.calendar()` 在工作区时区内复用[日历索引](../crates/application/src/meros_graph/calendar.rs)。其他显示时区按本次请求投影。只读闭包应尽快返回，连接写入和等待客户端由所有者线程以外的代码负责。
3. 已建立的日常索引同步推进。若来源修订与 `published` 相同，无需再发布。发现新修订时，在同一观察上更新活动视图，未打开组合视图时只发布提醒。即使目标查询返回“没有找到”，其余消费者仍能收到已验证的更新。若另一个活动窗口投影失败，保留本次查询结果，单独更新提醒并撤销失效的窗口基线。

常规读取使用 `CaptureMode::Incremental`，由 [VaultSession](../crates/vault/src/session.rs) 在读锁内直接从共享监听流取得变化。后台循环已取得提示时可用 `Watch` 传入。会话无法证明连续覆盖时退回完整核对，定期复核使用 `Verify`。

排查重复计算时，先对照 `ReadUpdate.source_revision` 和 `subscribers`，再看 `capture_ns`、`query_ns` 以及请求与订阅各自的 `calendar_work`。两处的 `expanded_documents` 记录增量更新时展开的文档数，完整窗口构建计入 `full`。`scanned_rows` 统计子区间筛选，`sorted_days` 统计当天议程排序。传给客户端的行数由[视图协议](vault-views.md)另行决定。

## 事务与故障边界

1. 文件写入先经过 [Vault 预检](vault-capture.md)和业务校验。独立写入者仍要用同一协作锁，外部编辑器可能绕过它。`commands()` 可以取得共用会话的命令对象，直接调用它不经过 Runtime 排队。
2. 持锁固定的观察可以直接传给投影。普通命令没有固定观察时，从同会话用 `CaptureMode::Committed` 读取已发布结果，保留尚未消费的外部变化。多个消费者更新见[视图协议](vault-views.md)。
3. [LiveGraph](../crates/meros-adapter/src/live.rs)的事务只修改进程内 Store。投影错误不能回滚已经同步的文档。收到 `PublishedCommand` 时先读取 `feedback`，再检查 `update`。`PublishedPlan.views` 失败时保留 `plan` 的成功结果。

| 错误 | 下一步 |
| --- | --- |
| `Full`、`Closed`、`Reentrant` | 该次请求未被接纳。分别处理排队压力、重建实例或取消递归调用 |
| `ResponseLost`、调用方断线或丢弃票据 | 已接纳的工作可能完成。核对原始记录和持久化决定后再判断能否重试 |
| 已发布但投影失败 | 使失效的视图停止复用，重新从 Vault 确立基线。若丢失了 `Watch` 提示且无法完整重放，改用 `Verify` |

## 接入根 Scope 后的目标

同一根下的多个普通 Scope 共享提交顺序。按子目录建多个写入分区会绕开跨 Scope 的父链、强依赖与权限检查。可以并行计算固定输入的候选结果，接纳时由根的写入方核对基线和权限。独立根可以各自调度，跨根移交另走[交接协议](vault-standard.md)。

在[统一提交提案](vault-architecture.md)中，若进程在业务提交后、交付票据前中断，重连先按请求身份查询持久化回执。确认结果后，图与日历按各自记录的游标追赶，增量缺失时重新装载。Runtime 队列、票据和进程内变化窗口均可丢失。这个恢复目标仍待实现，当前出错按上表处理。

## 复测

```sh
cargo test --locked -p mcbtodo-application --test concurrent_views
cargo test --locked -p mcbtodo-application --test daily_edit
cargo test --locked -p mcbtodo-vault --lib persistence::plan
```

[并发回归](../crates/application/tests/concurrent_views.rs)涵盖跨库复用相同业务 UUID、多读者共享、拒绝过期写入和投影失败后恢复。排队成本与文件阶段分开测，方法见[测量手册](vault-stages.md)。[迁移实验](archive/meros-runtime.md)保留早期进程内通道、分区、并行暂存和结果交付的对照。

<a name="怎样读这些数字"></a><a name="从文件到响应"></a><a name="同分区与独立分区"></a><a name="一份结果的交付成本"></a>
<a name="实盘和核心数对照"></a><a name="如何决定何时并行暂存"></a><a name="代码与运行成本"></a>

[按原章节标题查阅历史全文](archive/meros-runtime.md) · [工程历史目录](archive/README.md)
