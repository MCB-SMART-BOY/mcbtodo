# Android 签名覆盖验收

**本轮验收的目标是 GPUI 工作台 0.12.0。** 矩阵里的三个旧版本只用作隔离模拟器中的迁移起点。已经在使用 GPUI 的设备无需安装历史版本。

[Android signed upgrade](../.github/workflows/android-device.yml) 只在原仓库的 `main` 上手动触发。先核对主分支提交，再输入同仓签名 APK 的 GitHub release asset 数字 ID 和独立记录的 64 位十六进制 SHA-256。草稿候选和公开后的复测使用同一流程。若权限不足、资产不存在或摘要不匹配，任务会在启动模拟器之前失败。

### 未发布附件的访问范围

GitHub 对[草稿的可见性](https://docs.github.com/en/rest/releases/releases#list-releases)有额外限制。两条签名设备验收任务需要读取同仓未发布的 APK，使用 `contents: write` 的任务级授权。只在审核过的主分支手动运行。任务不会创建、修改或发布发行版。请勿为此提供个人令牌或签名密钥。

这项权限覆盖整个任务，任务内的 Action 仍能使用 `github.token`。检出与上传证据只使用固定到完整提交的 GitHub 官方 Action，检出不保留凭据。请勿引入来源不明的 Action 或运行未经审核的提交。

只有第一个下载脚本显式接收临时令牌。它在运行仓库代码之前向固定仓库的[附件接口](https://docs.github.com/en/rest/releases/assets#get-a-release-asset)发送 GET 请求，逐份核对摘要。签名包只在本次运行器的私有目录内传递。后续 Rust 驱动拒绝带有令牌环境变量的进程，测试证据不含 APK。

每条任务使用新的 GitHub 托管 Ubuntu 24.04 环境和独立的 Android 35 x86_64 虚拟设备。驱动只接受固定仓库、手动工作流和[托管运行器环境](https://docs.github.com/en/actions/reference/workflows-and-actions/variables)。专用临时目录、空闲端口、唯一的 emulator-5554、QEMU 属性、本次生成的 AVD 名或专属标识必须全部通过检查。连接后按 adb transport ID 发送操作。该命令不提供本机设备入口。

| 旧版公开 APK | versionCode | 旧界面新增标题 |
|---|---:|---|
| 0.1.0 | 1 | Meros-010-Offline |
| 0.2.0 | 2 | Meros-020-Offline |
| 0.2.1 | 3 | Meros-021-Offline |

1. 逐份校验旧版和 GPUI 0.12.0（code 5）的摘要、正式签名、包名、启动 Activity、x86_64 支持和无联网权限。旧版摘要与签名证书指纹固定在 [Rust 驱动](../xtask/src/android_device.rs)中。
2. 开启飞行模式并关闭 Wi-Fi 和移动数据。从旧版输入框输入标题并按 Enter，等待唯一的工作标题出现。通过覆盖安装保留原应用数据。
3. 正式版以 `dev.gpui.mobile.GpuiActivity` 统一处理首启、核对、工作台和备份。在同一 Activity 核对旧工作区、原世代和新世代、一项工作、无待核对请求及原库保留提示。按钮文字、所属应用和坐标都匹配才点击“确认使用副本”。受保护的核对页只记录已核对的摘要。等待系统核对对话框消失、正式应用界面可见后才检查清单画面。
4. 在 GPUI 工作项清单核对旧标题。按 Home 并确认系统桌面进入前台，从公开启动入口返回。检查原进程和任务编号，依次切换到 1348 × 720 横屏、720 × 1348 竖屏。每次都在重新点击任何控件之前核对清单标题及实际画面尺寸。
5. 确认竖屏控件可用后打开新增表单，实际输入 GPUI-Offline-After，按实时画面定位创建按钮，提交并检查详情。停止应用进程并从公开启动入口冷启，检查两条标题位于不同清单行，再带着两项工作重复前后台和旋转测试。最后再次停止进程、冷启并核对两项工作。

两条手动设备验收共用[启动检查](../xtask/src/android_device/startup.rs)。在安装旧包前，模拟器的桌面必须连续两次处于前台并获得窗口焦点。旧版界面无法识别时，驱动只在日志中保留节点计数与预先定义的系统提示类别，不保存原始 XML、窗口转储或提示文字。不能识别的遮挡会中止测试，不会自动确认。

## GPUI 中文输入 · 从旧版 0.2.0 升级后验证

只有 0.2.0 任务构建和启用[本仓的测试键盘](../xtask/src/android_device/ime-fixture/)。它使用独立且不发布的 Cargo 工作区。工作流先准备 stable 的 x86_64 Android 目标、NDK 30.0.16248370、SDK 37 和锁定的依赖，再通过 `cargo xtask` 离线构建。Rust 生成器以独立的 `ime-fixture` 特性生成一个输入法服务的四个系统回调，Rust 动态库负责按钮和输入。测试 APK 与正式包、预览包和 Lab 相互独立，不接受外部输入法 APK。驱动检查包名、服务、无额外权限、`testOnly` 和 16 KiB 对齐，使用临时测试证书签名并验签，在模拟器启动前移除签名材料。

测试键盘仅允许在专用模拟器中向 `io.github.mcbsmartboy.mcbtodo` 的合成标题输入框发送固定内容。每次点击都会核对虚拟机、包名、字段编号和文本类型。标题只允许多行纯文本类型 `0x20001`，或仅增加 Android 17 建议选择标志后的 `0x220001`。两种类型都必须禁止提取、全屏输入和个性化学习。其他包、非文本输入和密码输入均被拒绝。键盘不读取输入内容，不记录或保存输入，不请求联网权限。四个按钮是「预编辑」「确认」「预编辑+」「确认+」。前两项只发送「安卓排程验证」，后两项加上 🙂。不可安装到用户设备。

原有覆盖与两轮冷启动通过后，驱动仅在本任务专用 AVD 上启用该输入法，依次点击「预编辑+」和「确认+」。键盘底部预留 56 dp。驱动根据说明行和按钮的实际边界定位四个按键，点击前重新定位，遇到三键导航遮挡或标签缺失就停止。标题区必须显示「安卓排程验证」及表情，预编辑下划线应先出现再消失。提交后检查详情，恢复原系统输入法、停用测试键盘，再冷启检查原两条英文标题和新中文标题。工件里的 ime-ready、ime-composing、ime-committed、ime-created、ime-cold-all 和 ime-cold 截图用于人工复核。OCR 检查中文，画面检查表情所在位置和颜色，具体字形需对照截图。

## 0.2.1 的备份恢复

仅 0.2.1 的专用 AVD 在两次冷启动通过后继续。其他两条路线保留覆盖后的应用，不卸载。

1. 通过工作项清单的「…」→「备份本机工作区…」打开备份说明，核对未加密提示。在系统文件选择器的本地 Downloads 新建 mcbtodo-backup.tar。没有旧文件才继续，整个流程只使用合成工作区。
2. 等待「已回读并核对备份」显示两项工作和 SHA-256，在设备内独立计算下载文件的摘要。只有两者一致、专属模拟器及其连接仍有效、正式 APK 再次通过验证，才卸载此模拟器中的 mcbtodo。卸载后检查应用已消失、备份原样可读，再全新安装同一签名 APK。
3. 从「开始使用 mcbtodo」选择「导入工作区」。在系统文件选择器中只选择唯一同名文件。核对正式版备份、原工作区 UUID、迁移后世代、不同的新世代、两项工作、一条历史迁移记录和导出摘要。确认启用后检查两条标题，再冷启并重新检查清单和文件摘要。备份文件始终留在专用 AVD 内。

## 复核结果

三条任务均成功后，分别下载保留 14 天的 android-device 工件。核对 steps.txt 中的候选摘要、签名、安装版本、核对摘要和两次冷启动记录。对照 old-created.png、migrated.png、new-form.png、new-filled.png、created-detail.png、cold-1.png 和 cold-2.png，并检查相应的 OCR 坐标记录。每轮前后台与旋转测试另存 old 或 both 开头的 resumed、landscape、portrait 三张截图和 OCR 记录。0.2.1 另有 backup-menu.png、restored.png 和 restored-cold.png。系统选择器和受保护的备份对话框不截图。失败时也会上传已产生的证据。工件不含 APK、应用数据目录或凭据。

驱动按 720 × 1348、密度 290 的 GPUI 布局定位控件。布局、语言或字体变化可能导致识别失败，须结合失败截图复核。此流程覆盖 x86_64 API 35 上的三条单工作离线升级路径、一次中文输入测试和一条两工作备份恢复路径。ARM 真机、其他 API 级别和待核对请求场景需要独立证据。

在 Linux 上可运行以下无设备单测。它们只使用合成输入和私有临时文件。

~~~sh
cargo +stable test --locked -p mcbtodo-xtask --bin xtask android_device::
cargo +stable test --locked --workspace --manifest-path xtask/src/android_device/ime-fixture/Cargo.toml
~~~
