# mcbtodo for Android · 本地测试版 0.3.0-rc.1

一个 APK 包含 ARM64、x86_64 两种本地核心，最低 Android 8.0。首次打开会在应用私有目录创建独立的 SQLite 工作区。日常操作无需网络。应用没有联网或扫描外部存储的权限，导出与恢复都通过系统文件选择器完成。

本次源码内置核心 0.11.0-rc.2，`versionCode = 4`。本地测试采用独立包名 `io.github.mcbsmartboy.mcbtodo.preview` 和测试证书。**它看不到已安装的公开版数据。** 请保留 [Android 0.2.1](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.2.1) 及其数据。卸载或清除数据会删除所在应用的所有工作区、保留副本和未决请求。此阶段未发布正式更新。

## 日常使用与中断恢复

支持新增、改名、完成、重开和按状态筛选。编辑期间发生其他写入时，界面会保留草稿，等待再次核对。普通提交中断后，“确认结果”会在原工作区使用原请求编号与内容核对，不会自动重发。

以下操作位于主界面的“本机数据”。切换前先保存或取消编辑，处理未决请求。请预留能同时容纳原库、备份和验证副本的空间。

1. **升级旧库。** 0.2.1 的工作区使用核心 0.9.1。只有新版继承了旧应用私有目录时，才能检测到旧库。选择“检查旧库并创建升级副本”，核对根编号、世代、版本和工作数量，再确认切换。原库留在私有目录中，新核心只在副本上继续写入。旧版未确认的请求会显示原文和对应请求编号的回执查询结果，核对后手动归档。未查到回执时先核对现在的任务，再决定是否补录。保留的旧请求可从菜单查看。
2. **导出。** 选择“导出完整备份”，在可信的文件位置新建一个 tar 文件。核心先试恢复，应用写入后还会读回文件并核对 SHA-256。只有显示验证成功后才能视为可用备份。系统文件提供器可能关联云端，请自行选择位置。备份包含所选工作区的内容、历史和回执，采用明文，不包含应用的偏好设置、未决请求、待确认的预览或其他保留副本。
3. **恢复。** 选择“从备份恢复到新副本”，打开本版从 Android 导出的原始 tar。检查来源与摘要后确认切换。支持未压缩的专用布局，最大 256 MiB、8192 个条目、24 层路径。恢复会保留根和工作编号、建立新世代，详情见[离线恢复](../../docs/migration.md#单根-sqlite-换机演练)。同时修改不同副本不会自动合并。
4. **继续或切回。** 完成预览后退出，重新打开“继续上次核对”可继续确认。每次只保留最新一份待确认预览。若预览未就绪、源库或目标已发生变化，请重新检查。确认时应用原子切换私有索引。中断后请先刷新核对当前根与世代。重复确认同一份仍生效的预览不会重复切换。“切回上一个工作区”可依次切回曾经使用的新格式副本，每次都需预览确认。保留的 0.2.1 原库不能在新核心中直接选用。

若文件读写、校验或空间分配失败，请保留原始数据和已验证的备份。中断的外部文件可能不完整。应用不会在所选副本缺失时创建空库来替代它。

## 在电脑上恢复 Android 备份

先在手机上记下导出时的摘要，停止在手机上继续修改。把未修改的 tar 复制到电脑的私有目录中，只处理自己生成且已核对摘要的文件。使用配套的核心 0.11.0-rc.2。以下命令在当前目录下新建一个隔离的演练目录，恢复到不存在的目标路径。

```sh
umask 077
sha256sum mcbtodo-android.tar
# 核对手机显示的 SHA-256 后再执行余下命令
trial=$(mktemp -d "$PWD/android-restore.XXXXXX")
mkdir "$trial/backup"
tar -xf mcbtodo-android.tar -C "$trial/backup"
mcbtodo backup --verify "$trial/backup"
mcbtodo restore "$trial/backup" "$trial/restored"
mcbtodo --vault "$trial/restored" workspace head
mcbtodo --vault "$trial/restored" next
mcbtodo --vault "$trial/restored" audit
```

不提供跨设备同步、Markdown、Agent、工作流、桌面日历或多人协作。界面仍用 Android 原生控件，通过进程内 JNI 访问 Rust 工作区，无需桌面服务、IPC 或 Worker。列表只投影工作编号、标题、完成状态和就绪状态。普通编辑与回执重试会保留已有执行记录。

## 构建和检查

[Android 工作流](../../.github/workflows/android.yml) 在 Linux x86_64 主机上使用 JDK 21、Gradle 9.9.4、Android SDK 37、Build Tools 37.0.0、NDK r30 和稳定版 Rust。配置 `ANDROID_HOME`，在此目录执行以下命令。

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo test --locked --manifest-path native/Cargo.toml
gradle :app:assemblePreview :app:assembleDebug :app:assembleDebugAndroidTest :app:assembleRelease
```

应用模块在编译前构建两个 ABI 的 Rust 库。调试 APK 仅用于测试。工作流在干净的 x86_64 模拟器上运行带界面的新增、编辑、冲突、完成、重开和丢失回执检查。仪器测试假定工作区为空，只在专用测试设备执行。

### 使用真实旧版逻辑生成测试库

在本仓库根目录执行以下命令。需要本地已有可信的 `android-v0.2.1` 标签。旧库由该标签自带的 Rust 桥和锁定依赖生成，数据均为测试内容。

```sh
set -eu
work=$(mktemp -d)
git archive android-v0.2.1 | tar -xf - -C "$work"
old="$work/apps/android/native"
mkdir -p "$old/examples"
cp apps/android/native/tests/fixtures/legacy_021.rs "$old/examples/fixture.rs"
CARGO_TARGET_DIR="$work/target" cargo build --locked --manifest-path "$old/Cargo.toml" --example fixture
MCB_ANDROID_021_FIXTURE="$work/target/debug/examples/fixture" \
  cargo test --locked --manifest-path apps/android/native/Cargo.toml -- --include-ignored
```

在专用设备上验证覆盖安装时，先安装用同一个测试证书、同一个 `.preview` 包名构建的 0.2.1 测试夹具，录入几条模拟任务，再安装版本号 4 的本地测试包。不要在两次安装之间卸载或清除数据。核对升级、重启后继续、导出、恢复、切回和受损文件拒绝。单独安装新版会打开空工作区。

## 独立预览版发行

1. 发布新的 APK 前，单独更新 [Android 版本](app/build.gradle)，递增 `versionCode`。在拟发行提交运行 Android 工作流，核对提交 SHA 和 `android-emulator-evidence`。CI 使用临时证书签署测试副本，不持有发行密钥。
2. 解压同一运行的 `android-unsigned` 产物，在解压目录执行 `sha256sum -c unsigned.sha256`。核对 `output-metadata.json` 中的包名 `io.github.mcbsmartboy.mcbtodo`、本次预览版的版本名、版本号 和输入文件名 `app-release-unsigned.apk`。
3. 在受控环境用 Android Build Tools 的 `apksigner` 和原发行证书签名。对最终的 `mcbtodo-android-<版本>.apk` 执行 `apksigner verify --verbose --print-certs`，核对证书 SHA-256 与 [0.2.1 预览版](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.2.1) 相同，再计算签名后 APK 的 SHA-256。
4. 使用同一提交的 `android-v<版本>` 标签创建独立的 GitHub 预发布，仅附签名后的 APK。在说明中列出文件摘要、证书指纹、对应的模拟器验收记录和上述数据限制。核心与桌面发行包仍各自发布。
