# mcbtodo 0.7.4 · 核心与客户端配对

**0.7.0 至 0.7.3 的工作区无需转换数据。** 本次沿用工作区 IPC v3、Worker 协议 v2、SQLite 格式和投影 v1。升级前请核对客户端要求的完整核心版本。

## 版本配对

| Rust SDK | 所需核心 | 使用建议 |
| --- | --- | --- |
| [0.8.3](https://crates.io/crates/mcbtodo-client/0.8.3) | [0.7.4](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.4) | 本次发行和[独立示例](../examples/sdk-daily) |
| 0.8.2 | [0.7.3](release-0.7.3.md) | 使用此 SDK 的应用保留核心 0.7.3 |
| 0.8.1 | [0.7.2](release-0.7.2.md) | [Desktop 0.8.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.8.0) 继续使用这一对版本 |
| 0.8.0 | [0.7.1](release-0.7.1.md) | 保留与旧 SDK 配套的核心 |

[SDK 建立连接时](../crates/client/src/session.rs)核对服务的构建版本。即使双方都使用 IPC v3，核心版本不匹配也会返回 `Incompatible`。本次核心发行不包含新桌面客户端。

## 日常命令和投影

[图适配器](meros-integration.md)要求 `meros` 至少为 0.4.4。本次[锁文件](../Cargo.lock)使用 `meros 0.4.4`、`libmeros 0.1.1` 和 `meros-dag 0.1.1`。独立 SDK 示例仅使用其中的 DAG 工具。无需额外安装服务。

升级依赖前，先用同一份 mcbtodo 0.7.3 源码[对照公开依赖与本地候选](https://github.com/MCB-SMART-BOY/meros/blob/bbc271bbaad9d87133750f2835d3a5167dcec700/docs/engineering/verification.md#candidates)。两次构建各通过 50 项图适配器测试，日常查询、过期修订冲突、完成后解锁与服务重启的结果一致，导出的 8 条投影记录逐字节相同。

在 Linux 上用 `cargo xtask replay --baseline /path/to/old/mcbtodo` 对照可信的旧核心和当前构建。[固定输入回放](engineering.md#重构期间必须保住的行为)检查就绪任务、阻塞原因、拒绝过期写入、完成后解锁和重启结果。投影记录逐字节比对。导出器版本参与[快照标识计算](contracts/mcbtodo-projection-v1.md)，升级后即使记录相同也会产生新的快照标识。回放使用样例副本，不操作个人工作区。

维护者可在干净检出运行 `cargo xtask crate-check --publish-dry-run`，逐包解开编译、核对来源和许可并预演发布。该命令不会上传包。

## 升级核心或 SDK

1. 确认所有客户端均有匹配版本。停写，退出客户端和服务，备份完整工作区、配置、服务单元和程序。更早的版本先读[跨版本切换说明](release-0.7.md)。
2. Linux 选择[发行包](../distro/README.md)或执行 `cargo install --locked --version '=0.7.4' mcbtodo`。Rust 应用使用 [SDK 0.8.3](client-sdk.md)。macOS 和 Windows 提供离线终端。
3. 用 `mcbtodo --version` 和 `mcbtodo doctor` 核对安装，按[服务切换步骤](../deploy/systemd/README.md#从旧版或其他渠道迁移)重启并确认进程路径。
4. 回退前先停写。确认没有新提交和未决写入时，可成套恢复升级前的程序和备份。已有新写入或无法确认时，保留当前库，按[恢复指南](migration.md)处理。
