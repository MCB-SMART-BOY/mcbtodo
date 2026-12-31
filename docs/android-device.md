# Android GPUI 离线设备验收

[Android signed GPUI](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/.github/workflows/android-device.yml) 使用 0.17.0 正式签名候选 APK（code 10），在全新的 Android 35 x86_64 模拟器中验证工作台、同版备份恢复和中文输入。作业只在原仓库的 `main` 分支手动运行。先核对主分支提交，再输入同仓发行附件的数字 ID `asset_id` 和独立记录的 64 位十六进制 `sha256`。

本仓只用未公开的临时草稿向验收作业提供 APK。验收通过后，核对签名、来源和摘要，由 [Desktop 发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)提供 APK 和 `SHA256SUMS.json`。校验清单的 `records["provenance-android.json"].data` 保留原始来源信息。原始代码分别按两仓的 `android-v0.17.0` 标签追溯。

## 运行边界

- 草稿附件的读取需要任务级 `contents: write`。同一任务内的 Action 也能访问 `github.token`。只有第一个脚本显式接收临时令牌，在检出代码前向固定仓库的[附件接口](https://docs.github.com/en/rest/releases/assets#get-a-release-asset)发起 GET 请求，校验摘要后把 APK 留在本次运行器的私有目录。检出和上传只用固定到提交的官方 Action，检出不保留凭据。请勿提供个人令牌、签名密钥或其他 APK。
- [Rust 驱动](../xtask/src/android_device.rs)拒绝继承令牌、非托管运行器和其他工作流。当前接受 `io.github.mcbsmartboy.mcbtodo` 0.17.0（code 10），启动组件为 `dev.gpui.mobile.GpuiActivity`。检查正式证书指纹、签署者数量、v2 签名、最低 API 26、目标 API 37、arm64-v8a 与 x86_64 双架构，拒绝调试包和测试包。正式 APK 仅声明通知权限，验收不授予通知、联网或存储权限。
- 每次作业新建独立 AVD。驱动核对私有目录、空闲端口、唯一的 `emulator-5554`、QEMU 属性、本次随机生成的 AVD 名或专属标识，随后按 adb transport ID 发送命令。设备被替换、身份不符或已有应用时停止。没有连接本机设备的参数。
- 开启飞行模式，关闭 Wi-Fi 和移动数据。安装前检查[桌面稳定性](../xtask/src/android_device/startup/home.rs)，在 75 秒内要求同一桌面任务和窗口连续 15 秒获得焦点。只有空白 AVD 上经过两次定位的系统桌面无响应弹窗可以点一次「Wait」，然后重新计时。其他弹窗不自动确认。

## 一次运行验证什么

1. 全新安装后，从「开始使用 mcbtodo」选择「新建本地工作区」。首屏没有工具栏加号，驱动从无障碍树定位唯一可点击的「新建第一项工作」。通过 GPUI 表单输入 `Meros-Offline`，核对表单及提交后的详情。冷启动后在「工作项」确认仅出现第一条标题，再用工具栏「＋」以同一表单创建 `GPUI-Offline-After`。
2. 冷启动并检查两个英文标题各出现一次且分属两行。按 Home 后确认系统桌面进入前台，从公开启动入口返回，依次切换到横屏、竖屏。每次在点击其他控件前检查进程、任务编号、画面尺寸和清单标题。再次冷启动核对两项工作。
3. 从「更多视图与命令」打开「备份本机工作区…」，核对未加密和保存后回读的提示。在系统文件选择器的本地 Downloads 新建 `mcbtodo-backup.tar`，同名文件已存在时停止。核对完成页的两项工作和 SHA-256，用设备端 `sha256sum` 独立比较文件摘要。用 `toybox tar -xOf` 只读查看归档中的 `android-handoff.json`，检查 GPUI 来源、快照与来源游标一致、工作区 UUID、原世代、版本以及无既有核对记录和待处理请求。元数据只在内存解析。
4. 只有签名 APK 再次验签通过、专用模拟器进程和连接仍有效、工作台处于前台且备份摘要一致，才卸载这台模拟器中的应用。检查应用已消失、备份仍可读，然后全新安装同一个 APK。首屏选择「导入工作区」，在系统选择器中只选唯一同名文件。核对正式版备份、同一工作区 UUID、原世代与版本、不同的新世代、两项工作、零条以往迁移核对记录及同一个摘要，才点击「确认使用副本」。确认后和再次冷启动后均核对清单，复查原备份摘要。
5. 恢复通过后启用本仓的[独立测试键盘](../xtask/src/android_device/ime-fixture/)。点击「预编辑+」和「确认+」，检查中文标题、表情位置和组合下划线的出现与消失。提交后核对详情，恢复原输入法、停用测试键盘，再冷启动检查两条英文标题和「安卓排程验证🙂」。输入阶段失败也会在连接身份仍有效时尝试恢复输入法，任一验收或清理错误均令任务失败。

测试键盘由最新 stable Rust、独立 Cargo workspace 和 `cargo xtask` 离线构建。它仅有测试用途，检查 `testOnly`、服务、无额外权限、x86_64 和 16 KiB 对齐，签名必须匹配本次生成的一次性证书。模拟器启动前删除签名材料。键盘仅向指定虚拟机上正式应用的标题框发送固定文本，核对包名、字段编号、文本类型及禁止提取、全屏、个性化学习的标志，不读取输入内容。

## 复核与主机测试

作业保留 14 天的 `android-device-<run_id>-<run_attempt>` 工件。检查 `steps.txt` 中的签名、APK 摘要、各次冷启动和工作区核对结果。对照 `first-*`、`second-*`、`cold-1`、`resumed`、`landscape`、`portrait`、`cold-2`、`backup-menu`、`restored`、`restored-cold` 和 `ime-*` 的截图及相应 OCR 记录。OCR 依赖 720 × 1348、密度 290 的布局，表情字形需结合截图复核。系统文件选择器和受保护的确认对话框不截图。失败时保留已有合成证据，工件不含 APK、备份文件、原始 XML、应用数据目录或凭据。

在 Linux 主机上，以下检查不启动模拟器。设备上的实际输入、旋转、文件选择和恢复仍需手动作业的运行记录。

~~~sh
cargo +stable test --locked -p mcbtodo-xtask --bin xtask android_device::
cargo +stable test --locked --workspace --manifest-path xtask/src/android_device/ime-fixture/Cargo.toml
~~~
