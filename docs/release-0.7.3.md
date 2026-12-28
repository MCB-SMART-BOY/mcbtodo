# mcbtodo 0.7.3 · 重建任务依赖图

**已有 0.7.0 至 0.7.2 工作区无需转换数据。** 本次沿用投影 v1、工作区 IPC v3、Worker 协议 v2 和 SQLite 格式。常用命令维持原有行为。此前的[依赖完整性与回滚修复](release-0.7.2.md)仍然生效。

## 为什么不能用内部编号合并两份投影

同一份 Markdown 库的两个副本可以各自创建任务。测试中一个消费者里的复核任务和另一个消费者里的实现任务恰好获得了相同的库内编号，连投影 Store 的标识也相同。跨副本请用原库身份、对象种类与业务 UUID 重新查询。先在源数据中解决编辑冲突，再导出一份完整快照。直接将两份完整快照依次导入会把缺失的旧记录当成删除。

[图适配器](../crates/meros-adapter/src/model.rs) 用 Meros 0.4.3 的同一份声明创建实时图和投影图。以两份独立导出为起点，分别增量更新到合并后的完整快照，再从磁盘全量重建。三条路径都得到 10 个实体、13 条引用，记录摘要和依赖结果相同。重复 UUID 被拒绝，故障注入后保留旧状态，重试可以正常提交。详见[合并验证](meros-integration.md#两份独立编辑怎样得到相同的依赖图)。

## 日常操作对照

在 Linux ARM64 上，将 [0.7.2 发行程序](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.2)和 0.7.3 分别放在隔离的临时 HOME 中，使用同一组[任务样例](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/vault)。查询、过期修改的拒绝与退出码、完成任务后的解锁结果及重启复查共 12 份输出逐字节一致。在 UTC 的 `2026-11-20T00:00:00Z` 导出[同一份投影](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/projection-vault)，8 条记录逐字节一致。清单只改变导出器版本和快照标识。

## 版本配对

| SDK | 核心 | 隔离工作区实测 |
| --- | --- | --- |
| 0.8.2 | 0.7.3 | 独立示例通过 |
| 0.8.1 | 0.7.2 | 独立示例通过 |
| 0.8.1 | 0.7.3 | 连接返回 `Incompatible`，没有写入 |
| 0.8.0 | 0.7.1 | 独立示例通过 |
| 0.8.0 | 0.7.3 | 连接返回 `Incompatible`，没有写入 |

**使用 [SDK 0.8.1](https://crates.io/crates/mcbtodo-client/0.8.1) 的 Desktop 0.8.0 应保留 [核心 0.7.2](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.2)。**

**使用 [SDK 0.8.0](https://crates.io/crates/mcbtodo-client/0.8.0) 的客户端应保留 [核心 0.7.1](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.1)。** 这些 SDK 均会精确核对核心版本号。桌面客户端与组合包独立发行。

## 升级核心或 SDK

1. 先核对客户端要求的核心版本。停写，退出客户端和服务，备份程序、配置、服务单元和完整工作区。更早的版本先看[跨版本切换说明](release-0.7.md)。
2. Linux 可用[发行包](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.3)，也可运行 `cargo install --locked --version '=0.7.3' mcbtodo`。检查 `mcbtodo --version`、`mcbtodo doctor` 与[服务路径](../deploy/systemd/README.md)。本标签的[独立示例](../examples/sdk-daily)使用 [SDK 0.8.2](https://crates.io/crates/mcbtodo-client/0.8.2)。macOS 和 Windows 提供离线终端。
3. 回退前先停写。没有新提交时可成套恢复升级前的备份。已经产生新提交时请保留当前库，按[恢复指南](migration.md)处理。
