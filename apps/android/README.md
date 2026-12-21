# mcbtodo for Android · 0.2.1 预览

一个 APK 同时包含 ARM64 和 x86_64 的本地核心。最低 Android 8.0。安装后直接打开，首次进入时在应用私有目录创建 SQLite 工作区，无需服务器、外部存储或联网权限。

## 功能与数据

可以新增和修改任务、完成与重开任务、切换未完成和已完成视图。点击编辑后如有其他写入，界面会保留草稿，要求核对后再提交。应用被中断时，待确认请求保留在设备私有目录。再次确认会使用原请求 ID 和原内容核对回执。

这里是独立的本地工作区。当前没有跨设备同步、导入导出、Markdown、Agent、工作流、桌面日历或多人协作。**卸载或清除应用数据会删除本地工作区及未决请求。** 在提供导出和恢复前，建议只用来试用，保留重要事项的其他副本。更新时保留原应用，使用相同签名的新版 APK 覆盖安装。

Android 0.2.1（`versionCode = 3`）内置 mcbtodo 0.9.1。首次建库会先在私有暂存目录中初始化 SQLite，成功后再发布数据库文件。已有工作区沿用原数据和回执。

Android UI 使用原生控件，Rust 库在进程内持有工作区，直接调用 `Workspace`、`Resident`、业务命令和 SQLite 回执机制。此路径无需安装桌面核心，不经过 `mcbtodo-client` 0.10.1 或工作区 IPC 5，也不启动 Linux 服务或 Worker。

Java 层固定使用应用私有目录。JNI 请求只接受列表、新增、改名、完成和重开操作。列表每项仅返回工作 ID、标题、完成状态和就绪状态。指派、执行结果、复核意见等信息不会传给界面，普通编辑和回执重试会保留已有执行记录。

## 构建和检查

[Android 工作流](../../.github/workflows/android.yml) 在 Linux x86_64 主机上使用 JDK 21、Gradle 9.9.4、Android SDK 37、Build Tools 37.0.0、NDK r30 和稳定版 Rust。配置 `ANDROID_HOME`，在此目录执行以下命令。

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo test --locked --manifest-path native/Cargo.toml
gradle :app:assembleDebug :app:assembleDebugAndroidTest :app:assembleRelease
```

应用模块在编译前构建两个 ABI 的 Rust 库。调试 APK 仅用于测试。工作流在干净的 x86_64 模拟器上运行带界面的新增、编辑、冲突、完成、重开和丢失回执检查。仪器测试假定工作区为空，只在专用测试设备执行。

## 独立预览版发行

1. 在拟发行提交运行 Android 工作流，核对提交 SHA 和 `android-emulator-evidence`。CI 使用临时证书签署测试副本，不持有发行密钥。
2. 解压同一运行的 `android-unsigned` 产物，在解压目录执行 `sha256sum -c unsigned.sha256`。核对 `output-metadata.json` 中的包名 `io.github.mcbsmartboy.mcbtodo`、版本名 `0.2.1`、版本号 `3` 和输入文件名 `app-release-unsigned.apk`。
3. 在受控环境用 Android Build Tools 的 `apksigner` 和原发行证书签名。对最终的 `mcbtodo-android-0.2.1.apk` 执行 `apksigner verify --verbose --print-certs`，核对证书 SHA-256 与 [0.2.0 预览版](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.2.0) 相同，再计算签名后 APK 的 SHA-256。
4. 使用同一提交的 `android-v0.2.1` 标签创建独立的 GitHub 预发布，仅附签名后的 APK。在说明中列出文件摘要、证书指纹、对应的模拟器验收记录和上述数据限制。核心与桌面发行包仍各自发布。
