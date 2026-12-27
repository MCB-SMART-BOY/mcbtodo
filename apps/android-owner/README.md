# Android 本机工作区

本目录由 [GPUI 工作台](../android/README.md)调用。应用提供私有文件目录。[本机持有者](src/desk.rs)在进程内打开工作区，多个窗口共享同一个写入者。不要把系统选择器返回的 URI 作为工作区路径。

## 启动与写入

- [启动检查](../android/native/src/handoff.rs)先区分已有工作区、待核对的迁入副本和新安装。`prepare`、`import`、`confirm` 必传 `pending`，没有历史请求时使用 `null`。迁入时保留原请求和 `has_history`，确认时提交本次预览令牌。
- 已有工作区允许打开并查询设备上待核对的请求。缺少工作区却保留选择记录或日常写入记录时，阻止创建和导入。确认迁入或实际创建前再次持锁检查，不能凭之前的选择跳过复核。
- 写入结果不明时保留原请求编号，只查询回执。没有回执仍需核对。已确认写入后列表刷新失败，只刷新视图。

## 备份边界

1. [持有者](src/backup.rs)在设备记录锁下复核未决状态和本机根权限，借用当前写入者生成一致快照。Android 上不能另开正在使用的库。
2. [归档与核验](../android/native/src/handoff/backup.rs)将快照打包，在临时目录试恢复，核对回执并发布私有归档。`backup` 成功仅表示私有归档就绪。
3. [系统文件桥](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/android/transfer)只使用系统选择器明确返回的 `content` URI。导出需要读写权限，写入、关闭、独立回读均成功后才能显示摘要。取消或授权不足不能报告成功。

失败响应包含 `ok: false`、[原因码和阶段](../android/native/src/handoff/failure.rs)，由文件桥选择提示。不要在错误或日志中记录 URI、令牌或原请求。`sync_failed` 表示私有文件已发布但同步未确认，禁止继续写外部文档。发布前失败时不得清理已有归档。成功和失败都可附带 `warning: private_cleanup`，保留主结果。

## 主机验证

从仓库根目录使用最新 stable Rust 执行。低空间测试需要 Linux、Bubblewrap 和用户命名空间，使用独立的 8 MiB 临时卷。

```sh
cargo +stable test --locked --workspace --manifest-path apps/android-owner/Cargo.toml
cd apps/android/native
cargo +stable xtask verify
cargo +stable xtask low-space
```

主机用临时合成库核验[交接与中断恢复](../android/native/tests/handoff.rs)、[备份与回执](../android/native/tests/gpui_backup.rs)及[平台回调生成器](../android/native/platform-dex)。[Android 专用测试](tests/android_desk.rs)需要额外在隔离设备上执行。正式工作台的系统选择器、回读和输入法另见[设备验收](../../docs/android-device.md)。
