# 一次变化如何更新多个视图

<a name="一次-vault-变化如何更新五个消费者"></a>

组合查询把依赖图、大纲和日历交给客户端。提醒留在 Daemon，搜索复用大纲。五个消费者可以共享同一次已验证的观察。独立的原生 WorkItem 查询和单独查询走[另一条读取路径](daemon-submission.md)。

## 如何共享

1. [VaultSession](../crates/vault/src/session.rs)产生 `VaultObservation`。其中的 `Arc<Vault>` 是可读取的完整状态，`ChangeBatch` 是按 UUID 合并的变化。`Committed`、`External` 和 `Deleted` 分别标明最后识别的结果。相同字节本身无法证明写入者身份。
2. [实时图服务](../crates/application/src/meros_graph/live.rs)比较 `base` 和上次消费的来源修订。无基线、跳过修订或读取失败时，从完整状态重新建立索引。相同对象在两个版本之间多次修改，只需把新的结果投影一次。
3. [投影代码](../crates/application/src/meros_graph/projections.rs)维护窗口、排序和提醒关联。[Daemon](../apps/mcbtodo-daemon/src/runtime/views.rs)只保留一个活动窗口。尚无窗口时维护提醒，无需预先生成整份日历。失败后沿用上一份有效提醒，下一次正常读取重新核对。
4. [客户端 ViewCache](../crates/protocol/src/views.rs)按时区和日期范围发出请求。接收所有帧、验证基线、索引和 UUID 后才安装结果。TUI 可能继续持有旧版大纲，写入新版本时须保持旧读者看到的内容不变。

## 哪些工作必须做

| 业务变化 | 应检查的范围 | 客户端如何更新 |
| --- | --- | --- |
| 改标题、正文、截止日 | 文档修订、可见标签及日期窗口。没有状态或边变化时跳过图事务 | 换相应大纲行，必要时更新图标签和日历 |
| 完成或重新打开 | 本项状态、仍未满足的直接前置、直接后继的阻塞变化及关联提醒 | 纯状态变化可发 `GraphState`。同批另有结构变更时改用完整行 |
| 增删、移动、改依赖 | 最终图和引用合法性，旧行位置能否复用。结构变化可能重建拓扑 | 显式删除、插入和替换行。缺行不等于删除 |
| 日历或提醒变化 | 日期范围、时区、重复规则与目标活跃性 | 日历有变化时替换整个窗口，提醒仍由服务端去重和投递 |

例如 A 完成、B 和 C 都依赖 A，但 C 还有未完成的前置 X。B 从阻塞变就绪，C 的阻塞位保持不变。`why C` 应只列 X。验证时同时检查图上的状态和[日常索引](../crates/application/src/meros_graph/daily.rs)中的原因，两者发生变化的范围不同。

## 接收补丁

- 当前版本得到空补丁。最近一次转换的旧版本可以得到补丁。更早版本或窗口切换时要接收完整行。新服务进程无法继续旧版本链。
- 请求没有基线时重新核对正文。不同于工作区设置的时区或缺少图服务时，`Views` 可以走独立加载和完整响应。`Daily` 另有分页版本，不能用视图版本续页。
- 客户端 `graph_version()` 仅在图内容改变时需要刷新对应展示索引。大纲变化无需强制重建图布局。断帧、非法序号或 UUID 不匹配时保留旧完整结果并重新请求。
- [TUI 接收逻辑](../crates/tui/src/tui/daemon_views.rs)还需丢弃过期的异步结果。传输成功并不保证用户仍处在原来的窗口。

## 验证

```sh
cargo test --locked -p mcbtodo-client --test views_ipc
cargo test --locked -p mcbtodo-application --test concurrent_views --test vault_stages
cargo test --locked -p mcbtodo-tui --lib watch_tests
```

对照[外部编辑捕获](vault-capture.md)、[多视图基线实验](archive/vault-views.md)和[批次与结构更新](vault-plans.md)，分别记录处理的文件数、图节点数、传输行数与最终结果。

<a name="外部修改的可靠性边界"></a><a name="复现和口径"></a><a name="1024-节点实测"></a><a name="分阶段耗时"></a>
<a name="尺度与下一步"></a>

[按原章节标题查阅历史全文](archive/vault-views.md) · [工程历史目录](archive/README.md)
