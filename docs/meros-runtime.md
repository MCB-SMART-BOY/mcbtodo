# 使用 Meros Runtime 执行图服务

<a name="mcbtodo-图服务迁移到-meros-runtime"></a>

[MerosWorkUnitGraph](../crates/application/src/meros_graph.rs)把图、日常索引和组合投影交给一个所有者线程。在 Daemon 内，同一份 Vault 的相关操作依次执行。不同 Vault 可以各自创建实例并行运行。这个分区的排序范围仅限本进程中提交到该实例的作业。

## 在哪里执行

| 需求 | 接口 | 交付方式 |
| --- | --- | --- |
| 一次同步查询 | `query`、`query_profiled`、`views`、`reminders` | 调用者等待所有者处理。`query_profiled` 还返回分段统计 |
| 保持主循环响应 | `submit_views`、`submit_daily` | 立即尝试入队，返回 `Ticket`。按调用环境使用 `wait()` 或 `await` |
| 提交并刷新 | `submit_command`、`submit_edit`、`submit_done`、`submit_done_batch` | 在一次作业内执行应用用例并观察提交结果，分开返回业务回执和投影状态 |
| 日常工作台与计划 | `submit_planning` | [日计划处理](../crates/application/src/meros_graph/daily/planning.rs)接收 `PlanRequest`，列表、工作台、草稿、调整、确认和撤回共用入口 |
| 从应用提交底层编辑批次 | `submit_plan` | 传入 `Vec<PlanEdit>` 及视图范围，返回带 `plan` 与 `views` 的 `PublishedPlan`。用户计划中的选择和审批由上面的日计划接口负责 |

`new()` 使用严格预检。`start_live(session)` 使用传入会话，[Daemon 装配](../apps/mcbtodo-daemon/src/runtime.rs)选择本地增量或受管理模式并附加解析缓存与撤回状态。`snapshot()` 单独创建交换快照消费者，输入契约见[Meros 集成](meros-integration.md)。

每个实例可以排队 64 项，另有一项正在执行。`execute` 等待入队和结果，`submit` 在队满时立即拒绝。调用者可能先解析根目录或校验参数，异步提交不保证整段调用都没有同步工作。票据只消费一次，需要多个读者时分发已经取得的 `Arc`。同一个所有者线程不能递归调用本分区。

## 事务与故障边界

1. 文件写入先经过 [Vault 预检](vault-capture.md)和业务校验。独立写入者仍要用同一协作锁，外部编辑器可能绕过它。`commands()` 可以取得共用会话的命令对象，直接调用它不经过 Runtime 排队。
2. 持锁固定的观察可以直接传给投影。普通命令没有固定观察时，从同会话用 `CaptureMode::Committed` 读取已发布结果，保留尚未消费的外部变化。多个消费者更新见[视图协议](vault-views.md)。
3. [LiveGraph](../crates/meros-adapter/src/live.rs)的事务只修改进程内 Store。投影错误不能回滚已经同步的文档。收到 `PublishedCommand` 时先读取 `feedback`，再检查 `update`。`PublishedPlan.views` 失败时保留 `plan` 的成功结果。

| 错误 | 下一步 |
| --- | --- |
| `Full`、`Closed`、`Reentrant` | 该次请求未被接纳。分别处理排队压力、重建实例或取消递归调用 |
| `ResponseLost`、调用方断线或丢弃票据 | 已接纳的工作可能完成。核对原始记录和持久化决定后再判断能否重试 |
| 已发布但投影失败 | 使失效的视图停止复用，重新从 Vault 确立基线。若丢失了 `Watch` 提示且无法完整重放，改用 `Verify` |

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
