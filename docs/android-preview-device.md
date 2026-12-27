# Android 原生预览版迁出验收

**导入目标是 GPUI 工作台 0.12.0。** 源应用为另一个包名，只有使用过独立测试包的设备需要迁出工具。日常使用请安装正式工作台。

工作流进入核心仓库默认分支后，手动运行 [Android signed preview transfer](../.github/workflows/android-preview-device.yml)。这条独立路线使用 API 35 的 x86_64 专用模拟器，检查 `io.github.mcbsmartboy.mcbtodo.preview` 选中的工作区能否完整导入全新安装的正式版。正式版历史升级、中文输入和备份恢复另见[正式版设备验收](android-device.md)。

## 输入

把两份**原始签名**旧 APK 放入同仓单独的未发布验收草稿，保留草稿状态。迁出工具和正式 APK 取自同仓 Android 发行草稿，也可在发行后使用相同产物复测。工作流只下载已有附件，不修改草稿或发布任何文件。

| 输入 | 需要的值 |
| --- | --- |
| `preview_3_asset_id` | 预览版 0.2.1，code 3，验收草稿的附件 ID |
| `preview_4_asset_id` | 预览版 0.3.0-rc.1，code 4，验收草稿的附件 ID |
| `preview_5_asset_id` | 预览版迁出工具 0.3.0-migration.1，code 5，Android 发行附件 ID |
| `preview_5_sha256` | 上一行已签名迁出 APK 的 SHA-256 |
| `asset_id` | 正式 GPUI 0.12.0，code 5，Android 发行附件 ID |
| `sha256` | 上一行已签名正式 APK 的 SHA-256 |

四个 ID 须为不同的正十进制整数，两个摘要均为 64 位十六进制字符串。历史 3、4 的摘要已固定在工作流和 Rust 驱动中。任务限定原仓库 `main` 手动触发，读取草稿所需的 `contents: write` 仅在该任务声明。请先核对[未发布附件的访问范围](android-device.md#未发布附件的访问范围)。附件不可读、摘要不符或应用身份校验失败都会停止验收。禁止上传签名材料、用户数据或另行打包的旧版。

## 验收路径

驱动在启动前用 Android SDK 核对四个附件的包名、版本、启动入口、签名证书、x86_64 支持以及没有调试标记和联网权限。它只操作本次 GitHub 托管任务在私有临时目录创建的 `emulator-5554`，确认模拟器身份与名称，启用飞行模式并关停 Wi-Fi 和移动数据。使用 720 × 1348、密度 290 的竖屏。

安装预览版 3 前执行与正式版相同的[空机桌面检查](../xtask/src/android_device/startup/home.rs)。默认桌面须在 75 秒内连续稳定 15 秒。失焦、任务或窗口切换、读取失败或观测间隔超过 3 秒都会重新计时。仅在空机确认桌面无响应时最多选择一次「Wait」，随后重新观察。超时则停止，安装后不处理系统无响应提示。

1. 安装预览版 3，通过输入框创建 `From-Preview-3`。同签名覆盖安装 4，在「本机数据」中创建升级副本，核对工作区根不变、世代更换、版本 1 → 2 和原有一项工作，再确认切换。
2. 在选中的副本中创建 `Selected-Preview-4`。核对两项工作后覆盖安装迁出工具 5，检查未加密提示，通过系统文件选择器在本机 Downloads 新建 `mcbtodo-preview.tar`。拒绝覆盖旧文件。要求工具回读成功且显示两项工作，另在设备内核对文件摘要。
3. 保留预览版，并排全新安装正式版。通过「导入工作区」选择同一文件。核对来源是原生测试版、工作区根和来源世代对应第 1 步选中的副本、来源版本为 3、工作数为 2、无待核对请求、新世代不同且 SHA-256 一致，再确认使用副本。
4. 在 GPUI 清单确认两条来源标题分行显示，离线创建 `GPUI-Offline-After`。停止进程并冷启两轮，每次重新核对三行标题和文件摘要，最后确认两个包均在。全程不卸载应用。

## 复核与边界

在保留 14 天的 `android-preview-transfer-*` 工件中核对 `steps.txt`、`preview-3-created.png`、`preview-4-selected.png`、`preview-5-exported.png`、`preview-imported.png`、`new-form.png`、`new-filled.png`、`created-detail.png`、两张 `preview-cold-*.png` 和 OCR 记录。只有最后一条 PASS 及全部检查成功才表示通过。失败时也保留已有证据。受保护的核对页和系统文件选择器不截图。工件不包含 APK、原始界面 XML、迁出文件、应用数据目录或凭据。

历史 `.desktop.lab` 的 lab.1 和 lab.2 APK 只有 arm64-v8a 原生库。即使新版 Lab 迁出工具包含 x86_64 库，也需要单独的 ARM64 升级和导入证据。

在 Linux 上可离线运行设备驱动单测。命令不需要模拟器或连接设备，首次运行前需备好 Cargo 依赖。

~~~sh
cargo +stable test --offline --locked -p mcbtodo-xtask --bin xtask android_device::
~~~
