# mcbtodo 0.7.2 · 完整依赖与事务回滚

**从 0.7.0 或 0.7.1 升级无需转换工作区。** 日常命令、投影 v1、工作区 IPC v3、Worker 协议 v2 和 SQLite 格式保持兼容。[核心发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.2)提供 Linux 核心程序、两种架构的 Windows 和 macOS 离线终端、源码及这一版的 SDK。

## 版本配对

在 Linux ARM64 的隔离工作区中，分别让独立 SDK 示例连接以下服务，检查双窗口修改和回执恢复。

| SDK | 核心 | 结果 |
| --- | --- | --- |
| 0.7.2 | 0.7.2 | 示例通过 |
| [0.8.1](https://crates.io/crates/mcbtodo-client/0.8.1) | 0.7.2 | 独立注册表工程通过创建、重试、回执查询和改名。正式服务返回空依赖预览时 SDK 拒绝提交，游标不变 |
| 0.8.0 | 0.7.1 | 示例通过 |
| 0.8.0 | 0.7.2 | 连接阶段返回 `Incompatible`，没有提交写入 |

**使用 [SDK 0.8.0](https://crates.io/crates/mcbtodo-client/0.8.0) 的客户端请保留 [核心 0.7.1](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.1)。** 该 SDK 除了检查 IPC v3，还要求核心构建版本精确匹配。若客户端仍要求 0.7.1，请先保留原服务。工作区格式兼容和客户端版本要求需要分别核对。

## 升级核心或 SDK

1. 先停止写入，退出客户端与旧服务，备份工作区、服务单元、配置和程序。沿用原安装方式。使用 Cargo 时运行 `cargo install --locked --version '=0.7.2' mcbtodo`。核对[服务路径](../deploy/systemd/README.md)、`mcbtodo --version` 和 `mcbtodo doctor`，再启动服务。
2. 本标签的[客户端示例](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.7.2/examples/sdk-daily)使用 `mcbtodo-client 0.7.2`。已有独立的 [SDK 0.8.0](https://crates.io/crates/mcbtodo-client/0.8.0) 也使用 IPC v3，客户端请按所用版本的 API 构建。[桌面与组合包](../distro/README.md)按各自的发行记录选择。
3. 如需回退，先停写。升级后没有新提交时可以成套恢复先前备份。已有新提交时保留当前库，按[恢复指南](migration.md)处理。0.6 或更早版本请先核对[跨版本切换指南](release-0.7.md)。

## 哪些输入会被拒绝

直接向图适配器传入外部 Store 时，先注册依赖声明。旧版只从依赖来源出发查找实例，一条缺少来源的记录会被读成空图。现在 [GraphData](../crates/meros-adapter/src/graph.rs) 检查全部依赖实例，任一端缺失、多值、额外绑定以及未注册的声明都会报错。两条相同端点的依赖仍按重复边处理。有效任务图的业务排序保持不变。

[实时图](../crates/meros-adapter/src/live.rs) 用 Meros 0.4.2 的 `ObjectMap` 同步维护 UUID 和对象编号。原有引用阻止删除时，连同本批的状态和目录一起回滚。删除成功时，回执仍使用原有 UUID。历史、删除记录与快照代次由 mcbtodo 维护。详见 [Meros 集成](meros-integration.md)。

## 新旧程序的操作对照

在 Linux ARM64 的两个独立临时 HOME 中，用 [0.7.1 发行包](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.1) 和 0.7.2 分别初始化并载入同一份[任务示例](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/vault)。重复[前置任务场景](release-0.7.1.md#完成一项工作后下一项能否开始)。`next`、`why`、`show`、冲突错误及退出码、完成后解锁的 ID 和重启后查询等 12 份输出逐字节一致。传入过期修订仍返回 4，完成「实现 Sv39 页表映射」只解锁「实现地址转换」。

在 UTC 的 `2026-11-20T00:00:00Z` 观察[同一份投影样例](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/projection-vault)，8 条记录逐字节一致。导出器版本和包含它的快照标识会改变。另在[生命周期测试](../crates/meros-adapter/tests/lifecycle.rs)中将构建失败注入到零次和最后一次插入之后，均保留旧目录、代次与删除记录。取消注入后重试成功。这些故障由测试程序触发。

```sh
cargo test --locked -p mcbtodo-meros-adapter
cargo test --locked -p mcbtodo-application --features meros-graph --test meros_graph --test concurrent_views
cargo test --locked -p mcbtodo-vault --test projection_contract
cargo test --locked -p mcbtodo --test projection
```
