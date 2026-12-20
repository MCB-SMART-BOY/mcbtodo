# Daemon 的提交与查询

<a name="daemon-如何提交业务变化和共享查询"></a>

一个本机用户可以同时打开 TUI、GUI、多个 CLI 和 MCP 客户端。排查阻塞、重复读取或过期结果时，先找请求走的路径。Linux 服务的调用链从[接收连接](../apps/mcbtodo-daemon/src/server/connection.rs)进入[请求分派](../apps/mcbtodo-daemon/src/server/ipc.rs)，再到[应用服务](../crates/application/src/meros_graph.rs)。

本页说明 Markdown 服务的提交与视图。SQLite 根使用[常驻工作区](workspace-resident.md)与[持久回执](workspace-commit.md)。跨重启重试以原请求身份和原始内容为准。

## 一次业务操作

| 请求 | 谁执行 | 排序与可见性 |
| --- | --- | --- |
| `Daily`、`Views`、`Calendar`、`CalendarStream` | Daemon 提交到同一所有者线程，等待票据 | 相邻的相同查询可以合并。日常分页、组合视图补丁与单独日历的交付方式见下文 |
| `Edit`、`Done`、`DoneBatch`、`Planning` | [日常业务处理](../apps/mcbtodo-daemon/src/runtime/views/daily.rs)进入相同所有者线程 | 每个提交独立排序。计划列表只读私有目录，工作台从同一次观察构建三栏 |
| 截止日、依赖调整和单文档写入 | [写入分派](../apps/mcbtodo-daemon/src/runtime/views.rs)选择 `submit_command` 或直接 Vault 命令 | 命令成功后更新活动窗口。没有窗口时只向后台发布提醒结果并推进日常索引 |
| `QueryWorkItems`、`Outline`、`Inbox`、`WorkItemEvidence`、`WorkItemHistory`、`DeadlineContext`、`DocumentSource` 和依赖预览 | [参数校验和投影](../apps/mcbtodo-daemon/src/server/projection.rs)与单独日历共用 `submit_read` | 查询使用当前观察，连接线程只接收结果。需要读到自己的变更时先等写回执 |
| 单独的 `WorkUnitGraph` | [主循环](../apps/mcbtodo-daemon/src/server.rs)同步查询依赖图 | 使用 Meros 时，该入口要求完整核对并使组合视图在下次复用前重新核对 |
| 原生 `PreviewWorkItemBatch`、`CommitWorkItemBatch`、工作流宿主动作 | 主循环或 [WorkflowExecution](../crates/application/src/workflow_execution.rs)直接调用应用用例 | 文件锁约束协作写入。检查原生批次逐项结果，后续读取按失效标记与外部捕获规则刷新 |
| 计时、状态、专注报告 | Daemon 直接处理 | 队列先挑出这组请求，在途的图服务票据不会挡住计时器查询 |

每条连接处理一个请求，最多同时接纳 16 条。主循环按完整请求入队的先后次序分派有序业务操作。先建立连接的客户端可能更晚才发送完数据。图服务完成后通过 `eventfd` 唤醒主循环。慢客户端占用自己的名额。连接数上限与 [Runtime 队列容量](meros-runtime.md)是不同的限制。

## 先共享观察，再判断能否共享响应

假设外部编辑把一个截止日从周二移到周三。`today` 和 `calendar` 无论谁先发现这次变化，都由[同一会话](meros-runtime.md)读取、校验变更并推进已有索引。后续请求仍要核对是否发生了新修改。覆盖证据连续且来源修订相同时，可以复用文档及日历投影。两个命令需要的排序不同，各自生成响应。

- 主循环只合并相邻且条件匹配的读请求。合并在途查询前检查监听、当前工作区时区、读取锁和会话证据。
- `Views` 要求基线、窗口和时区相同。在工作区时区内，首个编码者生成的有序帧可以由多个读者共享。
- `Calendar` 和 `CalendarStream` 要求区间和显示时区匹配。每个连接仍按自己的单帧或分帧约定交付整个查询结果。单独日历没有组合视图的补丁基线。
- 中间插入写入、切换基线或窗口、收到外部事件时，后面的读者重新观察。没有额外等待时间来凑批，晚到的请求可能已错过合并。
- `Daily` 要求查询内容、页长、偏移和版本匹配。未指定日期的 `Today`、`Review` 在首页按工作区时区解析日期，跨日后重新匹配。
- 已完成的 `Views` 响应只保留当前版本空补丁和最近一次转换。更早的基线需要完整响应。对同一活动窗口主动丢弃基线会重新核对正文。初次打开或切换窗口也要收齐全部行，但可复用已验证的来源。[客户端更新规则](vault-views.md)说明如何应用或拒绝响应。

## 失败后如何判断

1. 先看是否已经得到业务回执。`projection_updated=false` 表示刷新未完成，先重读。收到 `ServiceUnavailable` 时检查服务、版本和 `meros-graph` 构建选项。关闭特性后日常请求不可用，普通投影与提醒仍共用 Daemon 的后备会话，组合视图返回完整结果。
2. 若断线、所有者退出或磁盘发布结果未知，先查文档、事件和计划状态。已入队的写入仍可能完成。遇到未决发布，按[恢复流程](storage-and-sync.md#transactions-and-compatibility)处理。
3. 对于连续异常编辑，检查 `VaultWatch` 标记与错误。相同错误可以合并日志，新的文件编辑仍要让客户端重读。提醒继续沿用最近一次有效版本。

## 验证

```sh
cargo build --locked -p mcbtodo --bin mcbtodo
cargo test --locked -p mcbtodo-daemon server::ipc::tests
cargo test --locked -p mcbtodo-daemon query_work_items_
cargo test --locked -p mcbtodo-daemon --no-default-features
```

[在途测试](../apps/mcbtodo-daemon/src/server/ipc/tests.rs)暂停所有者再放入读、写和计时器请求，并验证监听提示被提前取走、跨日和切换显示时区后的查询结果。[工作区查询测试](../apps/mcbtodo-daemon/src/server_tests.rs)覆盖启动修订复用、即时写入、目录重绑和无效目标。进一步测量见[各阶段成本](vault-stages.md)，早期四组对照及后续方向见[原始实验记录](archive/daemon-submission.md)。

<a name="增量核对的边界"></a><a name="同一组请求的对照"></a><a name="写入投影和后台分段"></a><a name="复测与后续决策"></a>

[按原章节标题查阅历史全文](archive/daemon-submission.md) · [工程历史目录](archive/README.md)
