# Android GPUI 工作台

[下载正式工作台 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/android-v0.12.0/mcbtodo-android-0.12.0.apk) · [签名和校验值](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.12.0)

正式包 `io.github.mcbsmartboy.mcbtodo` 支持 Android 8.0 及以上的 ARM64 与 x86_64 设备，内含本机核心，无需先装旧版。更新前核对签名和版本。**请勿卸载或清除数据**，这会删除私有工作区和未决请求。若安装程序要求先卸载，请停止操作。

## 备份与恢复

1. 先核对待处理的写入。在工作项清单右上角点“…” → “备份本机工作区…”，通过系统选择器新建 `mcbtodo-backup.tar`。备份含工作区、资源、回执和已确认的迁移记录，可能含有请求原文。**文件未加密**，请选择可信的私有位置。
2. 看到“已回读并核对备份”后，记下工作数量和 SHA-256。备份期间新增的工作可能不在快照内。取消、空间不足或校验失败时保留原库，另选新位置重试。请勿导入未验证的文件。
3. 在尚未创建工作区的正式版选择“导入工作区”。核对“正式版备份”、摘要、工作区编号、原世代及工作数量，确认后使用副本。已有工作区不能覆盖或合并。恢复保留工作区编号，产生新世代，原会话凭据失效。
4. 重启后复查任务和资源，核对完成前保留原设备数据。恢复只读核对留存的回执，不会重发请求。

工作区忙时可以稍后重新选择文件。如果有未决操作，先按原请求核对回执。如果状态无法读取或持有者异常中断，保留应用和数据，重开检查。备份需要当前本机根管理者的权限。**已回读并核对的文件可以保留**，仅有应用内临时副本清理告警时无需再次导出。

仍有旧原生版、`.preview` 或 `.desktop.lab` 数据时请查阅[对应版本的迁移说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/6d09deb18de72a7885cbd39c35484eeef912dc16/apps/android/README.md)。不要为查看回执点击旧版「确认结果」，它可能重新提交请求。

## 开发与验证

[Desktop 的 Android 宿主](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/android)通过[本机持有者](../android-owner)创建私有冷快照，调用 [`export_gpui`](native/src/handoff/backup.rs) 试恢复并校验备份。只接受系统文件选择器明确返回的 `content` URI。导入需要读取权限，导出并回读需要读写权限。取消、结果为空或授权不足时不得报告成功。不得猜测目标路径或在日志记录 URI、请求原文和令牌。

[交接接口](native/src/handoff.rs)的 `prepare`、`import` 和 `confirm` 必传 `pending`。无未决请求时显式传 `null`，有请求时保留原文，如实传递 `has_history`。确认时同时提交本次预览令牌。

交接失败只返回 `ok: false` 和[原因码及阶段](native/src/handoff/failure.rs)，由文件桥选择本地提示。`backup` 成功只表示私有归档已试恢复并发布，仍须由文件桥独立回读系统文档。`sync_failed` 表示私有文件已发布但目录同步失败，禁止写入外部文档。其他发布前失败时不要清理可能属于并发任务的归档。成功与失败都可附带 `warning: private_cleanup`，原结果保持不变。

从仓库根目录进入独立 Cargo workspace，使用最新 stable Rust。主机验证无需 SDK、设备或签名。

```sh
cd apps/android/native
cargo xtask verify
cargo xtask low-space
```

- `verify` 对当前引擎、[平台回调生成器](native/platform-dex)和 [xtask](native/xtask)执行格式检查、严格 Clippy 和测试，覆盖 [GPUI 备份恢复](native/tests/gpui_backup.rs)、归档校验、请求和回执。另测生成器的测试输入法回调，独立输入法工程由根目录的 `cargo xtask check-clients` 检查。
- `low-space` 需要 Linux、Bubblewrap 和用户命名空间。在私有 8 MiB 临时卷分别耗尽预览和确认所需空间，检查失败时没有发布副本，释放空间后可以重试并保留原件。
- [Android 工作流](../../.github/workflows/android.yml)在浅检出中运行上述检查。正式工作台全新安装、同版备份和恢复另见[设备验收](../../docs/android-device.md)。

独立迁出 APK 只保留手动打包和校验入口，见 `cargo xtask --help`。日常验证不构建、安装或上传它。复现已发布的构建和历史样本时，使用核心与 Desktop 仓库的 `android-v0.12.0` 标签及[当时的说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/android-v0.12.0/apps/android/README.md)。
