# mcbtodo 0.7.1 · 依赖查询和投影

**从 0.7.0 升级无需转换数据。** 本次更新核心程序、Rust SDK 和内部使用的 Meros 库，保留原有日常命令、工作区 IPC v3、Worker 协议 v2、SQLite 工作区格式、Markdown 文档与投影 v1 契约。

[核心发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.1) · [安装指南](../distro/README.md) · [客户端 SDK](client-sdk.md) · [Meros 集成](meros-integration.md)

## 升级核心或 SDK

1. 先停写，退出客户端和旧服务，保留完整工作区、配置、服务单元和旧程序。按原渠道更新。使用 Cargo 安装时运行 `cargo install --locked --version '=0.7.1' mcbtodo`。独立 Rust 客户端可用 `mcbtodo-client = "=0.7.1"`。
2. 核对 `mcbtodo --version`、[用户服务路径](../deploy/systemd/README.md)和 `mcbtodo doctor`。重新启动服务，确认当前工作区和任务符合预期。正在运行的进程不会因替换磁盘文件而自动切换版本。
3. 需要回退时先停止服务。仅在升级后没有新写入的情况下，成套恢复旧程序和升级前备份。已有提交时保留当前工作区，按[恢复指南](migration.md)处理。

桌面程序在[独立仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop)发行。使用桌面或组合安装件时，按发行记录核对实际包含的核心、SDK 与 IPC 要求。0.6 或更早版本请先读[跨版本切换指南](release-0.7.md)，包括旧程序名称与协议的变化。

## 完成一项工作后，下一项能否开始？

在 Linux AArch64 上用[原 0.7.0 发行程序](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.0)、[迁移前的源码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/84f813d1b9710efea418c77b54b997ff50015f34)和 0.7.1 构建的 CLI 作对照。为每一版设置独立临时 HOME。各自执行 `mcbtodo init`，再把[同一份示例 Markdown 库](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/vault)复制到各自的 `~/.mcbtodo/vault/`，启动 `mcbtodo serve` 后执行以下命令。表中省略 `mcbtodo` 前缀。

| 操作 | 两个版本观察到的结果 |
| --- | --- |
| `next --ids`，再查 `why "实现地址转换" --ids` | 前者列出「实现 Sv39 页表映射」，后者返回同一个前置任务编号 |
| 给 `done "实现 Sv39 页表映射" --ids --revision` 传入 64 个零组成的错误修订值 | 返回 `stale_version`，退出码 4。再次查询仍有原先的阻塞项 |
| `done "实现 Sv39 页表映射" --ids` | 只解锁「实现地址转换」。再次查询其前置任务时，未完成列表为空 |
| 停止并重新启动服务 | `next --ids` 仍返回「实现地址转换」，`show` 显示前置任务已完成 |

分别用稳定 UUID 和唯一完整标题定位两项工作。两版的 ID 列表、任务详情和冲突错误逐字节一致。这里核对的是应用可见结果，未比较包含实际执行时间的历史文件。

## 导出清单为何不同？

将[投影样例](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/projection-vault)复制到临时目录，按[投影契约](contracts/mcbtodo-projection-v1.md)在 UTC 的 `2026-11-20T00:00:00Z` 导出。两版写出的 8 条 `records.ndjson` 记录逐字节一致。[清单](contracts/vectors/valid/complete-snapshot/manifest.json)只有 `exporter.version` 和 `snapshot_id` 改变。投影标识包含导出器版本，比较实际内容时还要核对记录、来源和观察时间。

## 依赖变化

领域层使用 `meros-dag 0.1.1` 校验依赖顺序。图适配器从 `meros 0.3.1` 迁移到 `meros 0.4.1`，用 `Links` 在声明、写入和查询时共用一份角色定义，底层计算来自 `libmeros 0.1.0`。用户无需额外安装 Meros 服务。独立 SDK 示例只引入其中的 DAG 工具。

在完整仓库中可以复查依赖来源与导出契约。

```sh
cargo test --locked -p mcbtodo-xtask --test dependency_boundary
cargo test --locked -p mcbtodo-vault --test projection --test projection_contract
cargo test --locked -p mcbtodo --test projection
```
