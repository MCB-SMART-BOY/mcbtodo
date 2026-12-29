# Android 本机工作区

`mcbtodo-android-owner` 是 [Android 工作台](../android/README.md)内的 Rust 库。它在应用私有目录打开 SQLite 工作区，让多个视图共用一个写入者。切回旧视图、恢复备份或重启应用时，必须先认清原来的工作区和请求，才能判断一次写入是否已完成。

[验证启动保护](#验证启动保护) · [启动与写入](#启动与写入) · [备份边界](#备份边界) · [按失败阶段排查](#按失败阶段排查) · [主机验证](#主机验证)

## 验证启动保护

假设手机还保留着「核对字幕」的待查请求，工作区目录却不见了。在新库中查不到原请求的回执，用户可能误以为应该再提交一次。可以用下面的测试验证新建和导入都被阻止。

在 mcbtodo 源码根目录使用最新 stable Rust。首次运行需取得锁定的依赖。测试在临时目录中构造设备记录，无需连接手机。

```sh
(
  cd apps/android/native || exit 1
  cargo +stable test --locked --test handoff missing_gpui_root_with_device_history_never_offers_a_new_install -- --exact
)
```

应看到该测试名后跟 `ok`，统计有 `1 passed`。若显示 `0 passed`，先核对检出版本和用例名。

[测试](../android/native/tests/handoff.rs)检查缺库时的两个入口。只要还留有选择记录或写入日志，`prepare` 和 `import` 都应返回 `{"ok":false,"code":"workspace_changed","stage":"setup"}`。即使日志为空也保留原件。

## 启动与写入

[宿主入口](src/lib.rs)的 `handoff` 接收应用私有文件目录和 JSON 请求。系统文件选择器返回的 URI 只交给[文件桥](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/android-v0.16.0/android/transfer)，不能当作工作区路径。在没有旧库或历史记录的全新安装中，先发送以下启动检查请求。

```json
{"op":"prepare","pending":null,"has_history":false}
```

[启动检查](../android/native/src/handoff.rs)返回 `{"ok":true,"status":"fresh"}`。此时还没有创建工作区。只有用户选择「新建本地工作区」，宿主才能调用 [`open_or_create`](src/desk.rs)。其他结果按下表处理。

| 返回值 | 调用方接下来做什么 |
| --- | --- |
| `ready` | 用 `open` 打开已核对的私有工作区。存在待查请求时仍要允许打开原库查回执。 |
| `review` | 展示来源、工作数量和待核对记录。用户确认后，用本次预览的 `token` 调用 `confirm`。只有返回 `ready` 才打开副本。 |
| `ok: false` | 保留原库和设备记录，按 `code` 与 `stage` 一起判断。不能退回新建流程。 |

`prepare`、`import`、`confirm` 都要求提供 `pending`，无原请求才传 `null`。读取原安装的 `has_history`，确认迁入时沿用实际历史状态。已有工作区时不能用 `import` 覆盖。用户在预览页停留期间，原库或日志可能改变，确认迁入和真正创建前都要持锁复查。

Android 0.16.0 通过 [SDK 0.16.0 和进程内连接](../../docs/architecture.md)访问核心 0.12.3，使用 IPC 13。提交结果不明时保留原请求编号，重开后只查原回执。尚无回执就继续核对，不能自动重发。写入已有回执、清单刷新失败时只刷新视图。

## 备份边界

只有最后一步完成后，才能告诉用户「已回读并核对备份」。

1. **捕获快照。** [持有者](src/backup.rs)在设备记录锁下检查待查写入与本机根工作区权限，借用当前写入者在请求之间生成一致快照。不能为备份另开正在使用的库。
2. **生成私有归档。** [备份实现](../android/native/src/handoff/backup.rs)在临时目录试恢复并核对回执。`backup` 返回 `ok: true`、`count` 和 `sha256` 时，私有归档已就绪，用户选中的文件尚未核验。
3. **写入并回读。** [系统文件桥](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/android-v0.16.0/android/transfer/src/policy.rs)核对系统选择器返回的 `content` URI、读写授权和空目标。写入、关闭、重新打开并比对摘要都成功后才显示备份结果。取消或回读失败时保留原工作区。

## 按失败阶段排查

| `code` | `stage` | 处理 |
| --- | --- | --- |
| `workspace_changed` | `setup` | 检查原库位置和设备选择记录。禁止自动新建。 |
| `workspace_changed` | `verify` | 核对归档与迁移历史是否属于当前工作区。停止导出。 |
| `busy` | `setup`、`owner` 或 `verify` | 分别检查启动锁、当前写入者或试恢复。待占用结束后再由用户发起备份。 |
| `pending` | `ledger` | 先在原工作区核对未决请求，保留设备日志。 |
| `poisoned` 或 `recovery_required` | `owner` | 停止使用当前写入者，重新打开原库并核对结果。 |
| `identity_denied` 或 `identity_unavailable` | `identity` | 核对本机身份与根工作区管理权限。 |
| `sync_failed` | `sync` | 私有归档已发布，持久化仍未确认。不要继续写外部文档。 |

[完整错误映射](../android/native/src/handoff/failure.rs)把 `warning: private_cleanup` 单独附在成功或失败响应上。它不改变主结果。发布前失败时不能清理已有归档。日志中不要写入 URI、令牌或请求原文。

## 主机验证

从仓库根目录运行。第一条命令检查写入者共享、未决请求和权限。第二组检查交接、[备份与回执](../android/native/tests/gpui_backup.rs)以及[最小 DEX 回调生成器](../android/native/platform-dex)。

```sh
cargo +stable test --locked --workspace --manifest-path apps/android-owner/Cargo.toml
(
  cd apps/android/native || exit 1
  cargo +stable xtask verify
)
```

在 Linux 上还可用 Bubblewrap 和用户命名空间单独运行低空间测试。普通测试中它会显示为忽略。这次应看到 `no_space_during_review_leaves_the_original_retryable ... ok`。写满的是独立的 8 MiB 临时卷。

```sh
(
  cd apps/android/native || exit 1
  cargo +stable xtask low-space
)
```

[工作台多视图与重启用例](tests/android_desk.rs)只在 Android 目标上启用，主机显示零项时仍需单独验证。继续查看[宿主构建](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/android-v0.16.0/android/BUILD.md)、[Android 测试说明](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/android-v0.16.0/android/TESTING.md)和[签名 APK 隔离设备验收](../../docs/android-device.md)。
