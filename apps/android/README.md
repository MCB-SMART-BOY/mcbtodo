# Android GPUI 工作台与旧版迁移

**[下载正式工作台 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/android-v0.12.0/mcbtodo-android-0.12.0.apk)** · [签名、校验值和独立迁出工具](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.12.0)

已在用同包 GPUI 的设备直接更新即可。请勿先装旧版、卸载或清除数据。下表列出已有安装，供选择升级路径。

**不要为了查回执或解锁菜单点击旧原生版和旧 `.preview` 的「确认结果」。** 该操作会尝试重新提交原请求。保留原文，公开版直接升级后在 GPUI 核对。独立 `.preview` 可连同未决请求迁出。若没有查到回执，请先核实实际结果。

正式工作台由 [mcbtodo Desktop 的 Android 宿主](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/android)启动。本目录包含独立预览版的迁出工具和两种安装方式共用的[迁移器](native/src/handoff.rs)。最低 Android 8.0，支持 ARM64 与 x86_64。迁移在本机进行，无需联网。

**请保留原应用和数据。** 卸载或清除应用数据会同时删除私有工作区、保留副本与未决请求。请预留原库、临时备份和校验副本所需空间。只安装与当前应用签名兼容、版本号更高的更新。若安装程序要求先卸载，请停止操作并核对来源。

| 当前安装 | 应用 ID | 迁移方式 |
| --- | --- | --- |
| 已在用 GPUI 工作台 | `io.github.mcbsmartboy.mcbtodo` | 检查应用身份与签名，保留现有工作区。无需迁出 |
| 旧原生版 0.1.0、0.2.0、0.2.1 | `io.github.mcbsmartboy.mcbtodo`，版本号 1、2、3 | 使用同包名的正式工作台覆盖安装，首次启动核对升级副本。无需先导出 |
| 原生测试包 | `io.github.mcbsmartboy.mcbtodo.preview`，历史版本号 3、4 | 同测试证书更新至迁出工具 0.3.0-migration.1，版本号 5，使用系统文件选择器迁出 |
| Desktop Lab | `io.github.mcbsmartboy.mcbtodo.desktop.lab` | 在原 Lab 完成待查请求核对，使用对应的 Lab 迁出更新。未处理完的 SDK 请求会阻止导出 |

## 公开版覆盖安装

1. 首次启动先找 `files/workspace` 和 `workspace.selected` 所选副本。旧契约交给核心在独立副本上升级。已是现行格式时通过经校验的备份恢复到新世代。旧库保留。
2. 核对来源、根编号、世代和工作数量。有未决请求时，请细读原文及回执结果。可选“稍后核对”，重启后继续。只有确认使用副本才会切换到 `files/.mcbtodo/vault`。原工作区发生新写入时，旧确认失效，重新打开可核对更新后的副本。
3. 回执匹配须同时满足请求编号、原始内容和游标、根、世代、原生 Android 身份以及根作用域。未查到回执或内容不符时，结果仍然未知。核对不会发送请求。请先检查实际任务，再决定是否手工补录。原请求保留在旧偏好和私有迁移记录中。
4. 工作区、偏好或迁移记录异常时，保留原文件，检查存储空间后重试。选择索引损坏或目标缺失时不会新建空库。迁移中断后重启会继续核对，已确认的副本可以完成切换。

## 从独立测试包迁入

**先选好要带走的副本，再更新 `.preview`。** 迁出工具只读取当前选中的工作区。更新后无法切换副本或使用旧版恢复入口。请提前保存草稿和其他需要的副本。如需迁入旧版「导出完整备份」生成的 `mcbtodo-android.tar`，先看[普通备份的恢复步骤](#旧原生应用与普通备份)。

**请在正式版新建工作区之前导入。** 各包的私有目录相互隔离。已有正式工作区时不能覆盖或合并。若设备上还有公开旧版，先保留它的同包升级路径。请分别保管不同工作区的导出文件。

1. 打开更新后的“mcbtodo 预览版迁出”（`.preview`），在“迁出到正式版”首页点“选择位置并迁出”。即使旧库尚未升级或有待处理请求，也可以直接迁出。应用不会启用升级副本、归档或重新提交请求。迁出文件是明文，请在可信的私有位置新建文件，留意文件提供器的云端同步设置。
2. 应用按 `workspace.selected` 选择当前副本，保存切换记录、当前工作区的完整备份和单列的原始偏好 `pending`、`acknowledged`、`retired`。切换记录仅供追溯，其他副本的数据留在原应用中。导出程序先试恢复，再读回系统文件并比对 SHA-256。看到“迁出成功”后记下工作数量和 SHA-256。取消或失败时原数据留在应用内。请勿导入未验证的文件，检查空间和权限后点“重新选择位置并迁出”。
3. 在正式工作台首次启动时选择“导入工作区”，使用系统文件选择器选取原文件。逐项比对来源、摘要、任务数量和原请求。取消导入仅移除未启用的本机预览。确认后请复查清单并重启，验证离线修改仍然存在。
4. Lab 迁出使用同样的正式版导入入口。保留原 Lab 数据，等待新工作台核对成功后再决定后续处理。

## 正式工作台的备份与恢复

1. 在工作项清单右上角点“…”并选择“备份本机工作区…”。若有待核对的写入，先核对结果。以本机管理者身份选择保存位置，新建 `mcbtodo-backup.tar`。备份包含完整工作区、资源、回执和已确认的迁移记录，也可能含有历史请求原文。文件未加密，请使用可信的私有位置。
2. 看到“已回读并核对备份”后，单独记下工作数量与 SHA-256。导出期间新增的工作可能不在这份快照内。取消、存储空间不足或校验失败时保留原库，重新选择位置。请勿使用未通过校验的文档。
3. 在尚未创建工作区的正式版选择“导入工作区”。核对“正式版备份”、摘要、工作区编号、原世代和工作数量，确认使用副本。恢复保留工作区编号，产生新世代并使原会话凭据失效。恢复后检查任务和资源，再重新启动确认。请保留原设备的数据，已有工作区不能直接覆盖。
4. 首次迁移的旧请求与核对结果只供查阅。每次恢复都用副本中的账本复核旧回执，既不会提交请求，也不会把旧请求列为本次待处理项。连续备份与恢复会追加一条迁移记录，旧确认令牌不会带入新记录。

## 旧原生应用与普通备份

旧版「导出完整备份」生成的普通核心备份不含设备偏好、未决请求、其他副本或待确认预览。**GPUI 导入页不能直接导入这种普通 TAR。** 从旧 `.preview` 迁入时，如果原应用允许操作，请在「本机数据」中选「从备份恢复到新副本」，比对 SHA-256、根和工作数量，核对后「确认切换」。再用原测试证书对应的迁出工具更新。迁出文件还含有 `android-handoff.json`。请勿自行改写归档。

旧菜单不可用时保留现状，不要为解锁菜单重发请求。若只剩普通备份，可在电脑上用新目录恢复。已安装 GPUI 的设备请保持原样。

旧版离线操作在 [Rust 核心回归](native/tests/offline.rs) 和 [冲突、核对与恢复回归](native/tests/legacy_ui.rs) 中验收。这些 Rust 测试检查请求、回执和存储结果。原界面的触控、系统偏好和安装升级需要使用历史 APK 在隔离设备上另行验收。正式工作台和迁出工具分别负责日常操作和导出，迁出程序不会调用列表逻辑创建空工作区，也不会写入或确认一条旧请求。

两种 tar 均为未压缩的受限布局，最大 256 MiB、8192 个条目、24 层路径。跨包元数据最多 4 MiB，私有迁移记录最多 8 MiB。超限时保留原库和偏好，避免创建无法重新打开的记录。摘要可用于核对传输完整性，请只接受自己在可信设备上导出的文件。

在电脑上恢复**普通备份**时，先核对手机显示的摘要，停止修改源工作区。使用同一版本的核心 0.11.0，目标必须是新路径。详见[离线恢复](../../docs/migration.md)。

```sh
umask 077
sha256sum mcbtodo-android.tar
# 比对手机显示的 SHA-256 后再继续
trial=$(mktemp -d "$PWD/android-restore.XXXXXX")
mkdir "$trial/backup"
tar -xf mcbtodo-android.tar -C "$trial/backup"
mcbtodo backup --verify "$trial/backup"
mcbtodo restore "$trial/backup" "$trial/restored"
mcbtodo --vault "$trial/restored" workspace head
mcbtodo --vault "$trial/restored" next
mcbtodo --vault "$trial/restored" audit
```

## 接入与构建

宿主依赖 `mcbtodo-mobile = { path = "../android/native", default-features = false }`，通过 `mcbtodo_mobile::handoff::dispatch(files, request)` 调用。引擎本身是 Rust 库。宿主提供应用私有的 `getFilesDir()` 和经 Android 读取的原始偏好，禁止记录原文或令牌到日志。

| 操作 | 输入和结果 |
| --- | --- |
| `prepare` | 必传 `pending` 字符串或显式 null，`has_history` 表示存在其他历史偏好。仅 `fresh` 可提示新建，`ready` 可直接打开，`review` 需展示完整 `message` |
| `confirm` | 传同样的偏好与上一步的 `token`。在与宿主共用的 `state/android-open.lock` 内重验，持久化批准后以不覆盖的原子重命名发布 |
| `import` | 先由系统文件选择器将完整文档放在 `files/workspace.in.tar`，传偏好并核对 `sha256`。已持久化的预览不再依赖这份临时输入 |
| `cancel` | 仅传 `token`，只允许取消未确认的跨包预览 |
| `review` | 读取留存的工作区选择、请求原文和核对结果 |
| `export_lab` | 由 Lab 宿主拦截未决 SDK 请求后调用，输出 `files/workspace.out.tar`。原生 `.preview` 使用 Rust 库的 `dispatch` 与 `export_preview` |

正式版的本机持有者在排除未决写入后创建私有冷快照，释放打开锁及设置锁，再调用 `mcbtodo_mobile::handoff::export_gpui(files, backup)`。持有者全程持有备份锁。迁移器只接受 `files/.mcbtodo/<临时目录>/backup`，重新取得打开锁，检查根、迁移记录和快照，在私有目录试恢复打包后的字节并核对回执，最后原子发布 `files/workspace.out.tar`。宿主负责写入系统文档、回读核对和清理。此调用不接受界面指定的本机路径，也不重新打开正在使用的数据库。

应用升级检查与切换都不应调用 `Daily` 重放请求。确认记录和候选工作区先整体发布到 `files/.mcbtodo/android-handoff`，正式库一旦出现就不再创建替代目录。只在首次安装经用户明确选择后，由共用工作台负责空库初始化。

## 工程与平台边界

[Android 工作流](../../.github/workflows/android.yml) 使用最新 stable Rust、SDK 37、Build Tools 37.0.0 和 NDK r30。进入 `apps/android/native`，由同一个 Cargo workspace 管理引擎、[预览版迁出](native/preview)、[平台回调生成器](native/platform-dex)和 [xtask](native/xtask)。继承仓库根目录的 `rust-toolchain.toml`。构建保留 `Cargo.lock`、`.cargo/config.toml`、完整的成员目录、`app/src` 资源与清单、根目录许可证和第三方声明。

`cargo xtask apk` 在主机编译期构造一个最小的 `classes.dex`。预览版仅包含 `io.github.mcbsmartboy.mcbtodo.MainActivity` 的父类构造调用和 `onActivityResult`、`onClick`、`run` 三个原生方法。系统 `NativeActivity` 装入 Rust 共享库，Rust 在初始化时显式注册回调。系统控件使用现有 Android XML 资源。文件选择、权限校验、状态、迁出、归档回读和摘要核对都在 Rust 里处理。进程重建不会重放写入。源码树没有预制 DEX 文件、运行期代码生成或私有平台接口。

正式 GPUI 宿主可另外选取输入法和无障碍平台方法。试验键盘由独立的 `ime-fixture` 功能生成，正式宿主与迁出工具均不包含它。Android SDK 安装和发行证书签名属于独立步骤，官方工具可能需要 JDK。应用构建无需 Gradle、Java 或 Kotlin 源码编译器、d8 或 smali。

配置 `ANDROID_HOME`，安装 Rust 的 `aarch64-linux-android` 和 `x86_64-linux-android` 目标。在 Linux 上还需要 readelf、unzip。默认 NDK 路径为 SDK 下的 `ndk/30.0.16248370`，可用 `ANDROID_NDK_HOME` 指向相同版本。

```sh
cd native
cargo xtask verify
cargo xtask apk "$ANDROID_HOME" ../app/build/outputs/apk/preview
cargo xtask check-apk "$ANDROID_HOME/build-tools/37.0.0" ../app/build/outputs/apk/preview/app-preview-unsigned.apk
```

`verify` 包括格式、Clippy、工作区测试与仅用于验收的输入法 DEX 检查。`apk` 调用 Cargo 编译两个 ABI，使用 aapt2 打包资源并用 zipalign 对齐。`check-apk` 核对包身份、版本、应用名称、启动类、SDK、无权限声明、禁调试、禁明文流量、禁备份及云端和设备迁移的排除规则、唯一的回调 DEX 字节、SDK dexdump 校验、许可文件、仅含迁出资源的文件清单、两个原生库的架构与 16 KiB 对齐，并在同目录写出 APK 与元数据的 SHA-256。输出只有未签名迁出包，使用原测试包对应证书单独签名。升级前后分别用 `apksigner verify --verbose --print-certs` 比较证书。

CI 在专用 `mcbtest` 模拟器运行 `cargo xtask emulator`，检查首屏、系统新建文档、取消后重试按钮可用及进程不重启。手工验收时请在取消后实际点按重试，确认系统选择器重新打开。保存、回读摘要、跨包导入与冷启动另按[预览版迁出设备验收](../../docs/android-preview-device.md)核验。若已在该专用模拟器预置原历史界面的离线两条样本，可另用 `cargo xtask emulator-legacy` 核对冷启后的历史行。真实历史 APK 同证书覆盖、不同包导入、GPUI 编辑、恢复及两次重启仍需执行[设备验收](../../docs/android-device.md)。

## 复现三代历史和中断

从 `apps/android/native` 执行。需要包含三个公开 Android 发行标签的 Git 仓库。`history` 将每个标签解引用到 [固定的发行提交](native/xtask/src/history.rs)，不一致就停止。它在临时目录按各版本自己的锁文件构建旧桥，复现回复丢失和回执缺失，并检查升级、确认中断、旧库保留及离线写入。省略 `--samples` 可只运行测试。

```sh
umask 077
trial=$(mktemp -d)
cargo xtask history --samples "$trial/samples"
cargo xtask low-space
```

样本输出目录必须尚不存在。六个 `版本-matched` 和 `版本-missing` 目录含 `files/workspace` 和 `shared_prefs/decisions.xml`。前者已写入第二条任务并模拟回复丢失，后者只保留原始请求。将样本用于隔离测试设备时，先由原 APK 读取，再用同证书的新 APK 覆盖。确认原文、工作区身份和回执后，离线重启两次并新增任务。独立测试包还应验证已选副本、导入取消、文件损坏与已有正式库的拒绝行为。

`low-space` 要求 Linux、bubblewrap 和可用的用户命名空间。在私有 8 MiB tmpfs 中分别填满预览和确认所需的空间，释放后重新检查并切换。测试先检查挂载容量，宿主磁盘不参与填充。Android CI 将历史与低空间演练放在独立作业中，无需 SDK 或设备。
