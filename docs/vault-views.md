# 一次变化如何更新多个视图

<a name="一次-vault-变化如何更新五个消费者"></a>

组合查询把依赖图、大纲和日历交给客户端。提醒留在 Daemon，搜索复用大纲。今日工作、工作台、单独日历和原生 WorkItem 查询也能[共享工作区观察](daemon-submission.md)。要判断一次编辑的代价，分别看读了多少文档、重新展开了多少日历项、传给客户端多少行。

下文的版本是当前服务提供的观察依据。跨进程重启、恢复与移交需要[根、世代、顺序和摘要](vault-standard.md#身份与定位)。持久追赶的设计见[异常与裁剪](vault-architecture.md#异常追赶与裁剪)。

## 如何共享

1. [VaultSession](../crates/vault/src/session.rs)产生 `VaultObservation`。其中的 `Arc<Vault>` 是可读取的完整状态，`ChangeBatch` 是按 UUID 合并的变化。`Committed`、`External` 和 `Deleted` 分别标明最后识别的结果。相同字节本身无法证明写入者身份。
2. [实时图服务](../crates/application/src/meros_graph/live.rs)和[日常索引](../crates/application/src/meros_graph/daily.rs)各自比较 `ChangeBatch.base` 和上次消费的来源修订。修订断开时，受影响的索引从完整状态重建。一次批次中的同一 UUID 只需投影最终结果。
3. [组合投影](../crates/application/src/meros_graph/projections.rs)维护大纲、提醒关联和活动日历的版本。[Daemon](../apps/mcbtodo-daemon/src/runtime/views.rs)启动时核对工作区并发布提醒，等到首次需要日历时再展开日期范围。工作区校验失败后沿用上一份有效提醒。
4. [客户端 ViewCache](../crates/protocol/src/views.rs)按时区和日期范围发出请求。接收所有帧、验证基线、索引和 UUID 后才安装结果。TUI 可能继续持有旧版大纲，写入新版本时须保持旧读者看到的内容不变。

## 今日工作与日历

[日历索引](../crates/application/src/meros_graph/calendar.rs)保留一个组合视图的活动窗口，另可容纳一个窗口。已打开月历时，查询其中一天优先从月历筛选。区间超出已有范围时，单独查询可新建或替换附加窗口，活动月历仍保留。每个窗口按 UUID 累积待更新文档，到下次使用时才重新展开。若两个窗口都需要该文档，须分别按各自范围计算发生项。

单独日历保留文档顺序。今日工作与工作台共享当天按时间排序的行号，改标题无需重新排序。切换日期时，跨午夜的时间块按与当天的交集选入。即使文件没有变化，新的日期仍可能要扫描窗口行、排序当天议程或建立新窗口。工作台的待处理清单在换日后也要按新日期重新检查工作单元。

## 哪些工作必须做

| 业务变化 | 应检查的范围 | 客户端如何更新 |
| --- | --- | --- |
| 改标题、正文、截止日 | 文档修订、可见标签及日期窗口。没有状态或边变化时跳过图事务 | 换相应大纲行，必要时更新图标签和日历 |
| 完成或重新打开 | 本项状态、仍未满足的直接前置、直接后继的阻塞变化及关联提醒 | 纯状态变化可发 `GraphState`。同批另有结构变更时改用完整行 |
| 增删、移动、改依赖 | 最终图和引用合法性，旧行位置能否复用。结构变化可能重建拓扑 | 显式删除、插入和替换行。缺行不等于删除 |
| 修改日历标题或移动时间 | 检查发生项的数量、顺序、UUID 和发生键。时间变化还可能改变当天的成员与排序 | 行位置和身份稳定时，组合视图只发送变化的 `CalendarReplace` 行 |
| 发生项增删、重新排序或发生键改变 | 重用未变化文档的发生项，必要时重排窗口 | 无法确认原位置时，以 `CalendarClear` 加完整日历行替换窗口，空窗口也发送清除标记 |
| 提醒变化 | 提醒定义与关联目标的活跃性 | 提醒由服务端去重和投递 |

例如 A 完成、B 和 C 都依赖 A，但 C 还有未完成的前置 X。B 从阻塞变就绪，C 的阻塞位保持不变。`why C` 应只列 X。验证时同时检查图上的状态和[日常索引](../crates/application/src/meros_graph/daily.rs)中的原因，两者发生变化的范围不同。

## 接收补丁

本地 IPC 使用第 2 版，新增 `CalendarReplace`。请一起更新 Daemon、CLI、TUI 与 GUI，并重启服务。第 1 版客户端会在请求分派前被拒绝。Vault 文件格式和 MCP 协议没有随本次 IPC 变更而升级。

- 当前版本得到空补丁。最近一次转换的旧版本可以得到补丁。更早版本或窗口切换时要接收完整行。新服务进程无法继续旧版本链。
- 同一活动窗口主动清空基线会触发正文核对。首次打开或切换日期范围可以从可信的工作区观察生成完整响应。事件丢失、校验失败或定期复核到期时，仍需重新核对工作区。
- 临时指定其他显示时区时，从同一份 Vault 按请求时区重新投影，保留工作区时区的活动窗口。此类 `Views` 和关闭图服务时的组合查询都返回完整结果。修改工作区自身时区会使旧投影基线失效。
- `CalendarReplace` 要求基线匹配且位置严格递增。客户端逐行比对原 UUID 和发生键，拒绝在同一响应混用稀疏替换和窗口清除。单独的 `CalendarStream` 交付整份区间结果。`Daily` 另有分页版本，不能用视图版本续页。
- 客户端 `graph_version()` 仅在图内容改变时需要刷新对应展示索引。大纲变化无需强制重建图布局。断帧、非法序号或 UUID 不匹配时保留旧完整结果并重新请求。
- [TUI 接收逻辑](../crates/tui/src/tui/daemon_views.rs)还需丢弃过期的异步结果。传输成功并不保证用户仍处在原来的窗口。

## 验证

```sh
cargo test --locked -p mcbtodo-protocol --test views
cargo test --locked -p mcbtodo-client --features markdown --test views_ipc
cargo test --locked -p mcbtodo-application --lib meros_graph::projections
cargo test --locked -p mcbtodo-application --test concurrent_views --test vault_stages
cargo test --locked -p mcbtodo-tui --lib watch_tests
```

[投影测试](../crates/application/src/meros_graph/projections.rs)将标题、跨日、区间切换和周期身份变化后的结果与完整投影比较。[协议测试](../crates/protocol/tests/views.rs)验证补丁的身份和原子安装。对照[外部编辑捕获](vault-capture.md)、[多视图基线实验](archive/vault-views.md)和[批次与结构更新](vault-plans.md)，分别记录处理的文件数、图节点数、传输行数与最终结果。

<a name="外部修改的可靠性边界"></a><a name="复现和口径"></a><a name="1024-节点实测"></a><a name="分阶段耗时"></a>
<a name="尺度与下一步"></a>

[按原章节标题查阅历史全文](archive/vault-views.md) · [工程历史目录](archive/README.md)
