# mcbtodo for Android · 0.1.0 预览

一个 APK 同时包含 ARM64 和 x86_64 的本地核心。最低 Android 8.0。安装后直接打开，首次进入时在应用私有目录创建 SQLite 工作区，无需服务器、外部存储或联网权限。

## 功能与数据

可以新增和修改任务、完成与重开任务、切换未完成和已完成视图。点击编辑后如有其他写入，界面会保留草稿，要求核对后再提交。应用被中断时，待确认请求保留在设备私有目录。再次确认会使用原请求 ID 和原内容核对回执。

这里是独立的本地工作区。当前没有跨设备同步、导入导出、Markdown、Agent、工作流、桌面日历或多人协作。**卸载或清除应用数据会删除本地工作区及未决请求。** 在提供导出和恢复前，建议只用来试用，保留重要事项的其他副本。更新时保留原应用，使用相同签名的新版 APK 覆盖安装。

Android UI 使用原生控件。Rust 库在进程内持有工作区，调用与桌面私有核心相同的 `Workspace`、`Resident`、业务命令和 SQLite 回执机制。JNI 仅暴露有限的日常操作，不接受调用者身份、任意命令或外部工作区路径。Android 不启动 Linux 服务或 Worker，不依赖桌面的 GPUI 和核心安装路径。

## 构建和检查

[Android 工作流](../../.github/workflows/android.yml) 在 Linux x86_64 主机上使用 JDK 21、Gradle 9.9.4、Android SDK 37、Build Tools 37.0.0、NDK r30 和稳定版 Rust。配置 `ANDROID_HOME`，在此目录执行以下命令。

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo test --locked --manifest-path native/Cargo.toml
gradle :app:assembleDebug :app:assembleDebugAndroidTest :app:assembleRelease
```

应用模块在编译前构建两个 ABI 的 Rust 库。调试 APK 仅用于测试。工作流在干净的 x86_64 模拟器上运行带界面的新增、编辑、冲突、完成、重开和丢失回执检查。仪器测试假定工作区为空，只在专用测试设备执行。

发行输入是 `app/build/outputs/apk/release/app-release-unsigned.apk`。CI 不持有签名密钥。发行者在受控环境中用 Android Build Tools 的 `apksigner` 对验收后的 APK 签名，并核对证书指纹和文件 SHA-256。后续版本必须递增 versionCode 并沿用原证书。
