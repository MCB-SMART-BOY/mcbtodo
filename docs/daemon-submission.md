# Daemon 的提交与查询

<a name="daemon-如何提交业务变化和共享查询"></a>

一个本机用户可以同时打开 TUI、GUI、多个 CLI 和 MCP 客户端。排查阻塞、重复读取或过期结果时，先找请求走的路径。Linux 服务的调用链从[接收连接](../apps/mcbtodo-daemon/src/server/connection.rs)进入[请求分派](../apps/mcbtodo-daemon/src/server/ipc.rs)，再到[应用服务](../crates/application/src/meros_graph.rs)。

## 一次业务操作

| 请求 | 谁执行 | 排序与可见性 |
| --- | --- | --- |
| `Daily`、`Views` | Daemon 提交到同一图服务，等待票据 | 可以合并符合条件的相邻读请求。日常分页与视图补丁各用自己的版本 |
| `Edit`、`Done`、`DoneBatch`、`Planning` | [日常业务处理](../apps/mcbtodo-daemon/src/runtime/views/daily.rs)进入相同所有者线程 | 每个提交独立排序。计划列表只读私有目录，工作台从同一次观察构建三栏 |
| 截止日、依赖调整和单文档写入 | [写入分派](../apps/mcbtodo-daemon/src/runtime/views.rs)选择 `submit_command` 或直接 Vault 命令 | 命令成功后更新活动窗口。没有窗口时只向后台发布提醒结果并推进日常索引 |
| `QueryWorkItems`、`Outline`、`Calendar`、`CalendarStream`、`WorkItemEvidence`、`WorkItemHistory` | 连接线程共用 [QueryCache](../apps/mcbtodo-daemon/src/workspace_service.rs) | 在稳定读取边界复查目录与缓存。并发读可以早于一个尚未提交的写入。需要读到自己的变更时先等写回执 |
| 原生 `CommitWorkItemBatch`、工作流宿主动作 | [主循环](../apps/mcbtodo-daemon/src/server.rs)或 [WorkflowExecution](../crates/application/src/workflow_execution.rs)调用应用用例 | 文件锁约束协作写入。检查原生批次逐项结果，后续读取按缓存失效与外部捕获规则刷新 |
| 计时、状态、专注报告 | Daemon 直接处理 | 队列先挑出这组请求，在途的图服务票据不会挡住计时器查询 |

每条连接处理一个请求，最多同时接纳 16 条。主循环按完整请求入队的先后次序分派有序业务操作。先建立连接的客户端可能更晚才发送完数据。图服务完成后通过 `eventfd` 唤醒主循环。慢客户端占用自己的名额。连接数上限与 [Runtime 队列容量](meros-runtime.md)是不同的限制。

## 共享条件

假设两位读者都持有视图版本 V，且窗口和时区相同。

- 两个 `Views(V)` 已相邻排队时，主循环会检查监听、当前时区、读取锁和会话证据。满足条件便让第二位读者等待同一结果。首个编码者生成的有序帧可以由多个读者共享。
- 中间插入写入、切换基线或窗口、收到外部事件时，后面的读者重新观察。没有额外等待时间来凑批，晚到的请求可能已错过合并。
- `Daily` 要求查询内容、页长、偏移和版本匹配。未指定日期的 `Today`、`Review` 在首页按工作区时区解析日期，跨日后重新匹配。
- 已完成的 `Views` 响应只保留当前版本空补丁和最近一次转换。更早的基线需要完整响应。主动丢弃基线会重新核对正文。[客户端更新规则](vault-views.md)说明如何应用或拒绝响应。

## 失败后如何判断

1. 先看是否已经得到业务回执。`projection_updated=false` 表示刷新未完成，先重读。收到 `ServiceUnavailable` 时检查服务、版本和 `meros-graph` 构建选项。关闭特性后日常请求不可用，组合视图仍可独立加载。
2. 若断线、所有者退出或磁盘发布结果未知，先查文档、事件和计划状态。已入队的写入仍可能完成。遇到未决发布，按[恢复流程](storage-and-sync.md#transactions-and-compatibility)处理。
3. 对于连续异常编辑，检查 `VaultWatch` 标记与错误。相同错误可以合并日志，新的文件编辑仍要让客户端重读。提醒继续沿用最近一次有效版本。

## 验证

```sh
cargo build --locked -p mcbtodo-worker
cargo test --locked -p mcbtodo-daemon server::ipc::tests
cargo test --locked -p mcbtodo-daemon workspace_service_tests
cargo test --locked -p mcbtodo-daemon --no-default-features
```

[在途测试](../apps/mcbtodo-daemon/src/server/ipc/tests.rs)暂停所有者再放入读、写和计时器请求。[缓存测试](../apps/mcbtodo-daemon/src/workspace_service_tests.rs)覆盖并发冷加载和目录重绑。进一步测量见[各阶段成本](vault-stages.md)，早期四组对照及后续方向见[原始实验记录](archive/daemon-submission.md)。

<a name="增量核对的边界"></a><a name="同一组请求的对照"></a><a name="写入投影和后台分段"></a><a name="复测与后续决策"></a>

[按原章节标题查阅历史全文](archive/daemon-submission.md) · [工程历史目录](archive/README.md)
