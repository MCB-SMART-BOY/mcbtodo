# Android 签名覆盖验收

[Android signed upgrade](../.github/workflows/android-device.yml) 只接受手动触发。选择已经审阅的提交，输入同仓签名 APK 的 GitHub release asset 数字 ID 和独立记录的 64 位十六进制 SHA-256。草稿候选和公开后的复测使用同一流程。只有下载步骤使用只读令牌请求 [GitHub Release 资产](https://docs.github.com/en/rest/releases/assets?apiVersion=2022-11-28)。若权限不足、资产不存在或摘要不匹配，任务会在启动模拟器之前失败。

每条任务使用新的 GitHub 托管 Ubuntu 24.04 环境和独立的 Android 35 x86_64 虚拟设备。驱动只接受固定仓库、手动工作流和[托管运行器环境](https://docs.github.com/en/actions/reference/workflows-and-actions/variables)。专用临时目录、空闲端口、唯一的 emulator-5554、QEMU 属性、本次生成的 AVD 名或专属标识必须全部通过检查。连接后按 adb transport ID 发送操作。该命令不提供本机设备入口。

| 旧版公开 APK | versionCode | 旧界面新增标题 |
|---|---:|---|
| 0.1.0 | 1 | Meros-010-Offline |
| 0.2.0 | 2 | Meros-020-Offline |
| 0.2.1 | 3 | Meros-021-Offline |

1. 逐份校验旧版和 GPUI 0.12.0（code 5）的摘要、正式签名、包名、启动 Activity、x86_64 支持和无联网权限。旧版摘要与签名证书指纹固定在 [Rust 驱动](../xtask/src/android_device.rs)中。
2. 开启飞行模式并关闭 Wi-Fi 和移动数据。从旧版输入框输入标题并按 Enter，等待唯一的工作标题出现。通过覆盖安装保留原应用数据。
3. 通过 UpgradeActivity 核对旧工作区、原世代和新世代、一项工作、无待核对请求及原库保留提示。按钮文字、所属应用和坐标都匹配才点击“确认使用副本”。受保护的核对页只记录已核对的摘要。
4. 在 GPUI 工作项清单核对旧标题。按 Home 并确认系统桌面进入前台，从公开启动入口返回。检查原进程和任务编号，依次切换到 1348 × 720 横屏、720 × 1348 竖屏。每次都在重新点击任何控件之前核对清单标题及实际画面尺寸。
5. 确认竖屏控件可用后打开新增表单，实际输入 GPUI-Offline-After，按实时画面定位创建按钮，提交并检查详情。停止应用进程并从公开启动入口冷启，检查两条标题位于不同清单行，再带着两项工作重复前后台和旋转测试。最后再次停止进程、冷启并核对两项工作。

## 0.2.0 的中文输入

只有 0.2.0 任务下载 [Desktop 固定提交的测试键盘源码](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/c4bdd448c483a3e36245c6689fdd794ec21e3d34/android/tests/ime-fixture)。AndroidManifest.xml、TestIme.java、res/xml/method.xml 各自校验 SHA-256，该提交必须已公开可读。构建只使用这三个输入、Android SDK 和 JDK。驱动检查输入法服务声明和包名、拒绝额外权限，在私有临时目录签发独立的一次性测试证书，验签后移除签名材料，再启动模拟器。

原有覆盖与两轮冷启动通过后，驱动仅在本任务专用 AVD 上启用该输入法，依次点击「预编辑+」和「确认+」。标题区必须显示「安卓排程验证」及表情，预编辑下划线应先出现再消失。提交后检查详情，恢复原系统输入法、停用测试键盘，再冷启检查原两条英文标题和新中文标题。工件里的 ime-ready、ime-composing、ime-committed、ime-created、ime-cold-all 和 ime-cold 截图用于人工复核。OCR 检查中文，画面检查表情所在位置和颜色，具体字形需对照截图。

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
cargo +stable test --locked -p mcbtodo-xtask --bin xtask android_device::tests
~~~
