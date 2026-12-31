# Android GPUI 工作台

在手机上安排工作、核对结果，离线也能继续。比如筹备影展时，你可以对着片源检查字幕，亲自标记完成，换机时把工作和回执一起带走。工作区保存在应用内，不会自动同步到电脑。

[在 Desktop 发行页下载 Android 0.17.2](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.17.2) · [手机操作指南](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/android-v0.17.2/android/README.md) · [本次更新](../../docs/release-0.12.6.md#android)

**已有数据请先保留原安装。** 卸载或清空存储会删除应用内的工作区和待查记录。安装前，先按自己的情况选择。

| 现在的情况 | 下一步 |
| --- | --- |
| 第一次使用，没有旧数据 | [核对安装包](#核对安装包)后选「新建本地工作区」，[试记两项工作](#试记两项工作)。 |
| 原手机已有正式版 0.12.0 至 0.17.1 | [原地更新](#从正式版-0120-更新)。正常应回到原工作区。若突然要求新建，先停止。 |
| 换机，手里有正式版备份 | [先导入再使用](#备份与恢复)。导入不能覆盖已有工作区，也不能合并两边的修改。 |
| 原来用的是旧原生版、预览版或 Desktop Lab | [先辨认原应用](#从其他旧应用迁入)，不同包名的数据分开保存。 |

## 核对安装包

支持 Android 8.0 及以上的 ARM64 和 x86_64 设备。安装同一个 `mcbtodo-android-0.17.2.apk`，包名 `io.github.mcbsmartboy.mcbtodo`，版本码 12。应用内置核心 0.12.6，无需另装服务。

将 [APK](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/download/v0.17.2/mcbtodo-android-0.17.2.apk) 和 [Desktop 校验清单](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/download/v0.17.2/SHA256SUMS.json) 下载到同一目录。本次 APK 只在 Desktop 仓库公开。核对来源时，请分别查看[核心](https://github.com/MCB-SMART-BOY/mcbtodo/tree/android-v0.17.2)和[桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/android-v0.17.2)的同版标签。历史 0.13.0 的[核心仓原件](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.13.0)仅供核对旧安装。

在 Linux 上也可用 `jq` 和 `sha256sum` 检查原件。

```sh
apk=mcbtodo-android-0.17.2.apk
jq -er --arg file "$apk" '.sha256[$file] + "  " + $file' SHA256SUMS.json | sha256sum -c -
```

确认 APK 显示 `OK`。来源记录在 `SHA256SUMS.json` 的 `records["provenance-android.json"].data` 中。再按[签名核对步骤](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/android/BUILD.md#签名后核对)检查证书。摘要或签名不符、系统要求先卸载或降级时，停止安装。

## 试记两项工作

1. 在新建的空工作区点「新建第一项工作」，在「工作标题」输入「核对字幕」，点「创建工作」。
2. 打开「工作项」，点右上角「＋」，同样创建「全片试放」。重新打开应用，应能在清单里找到两个不同的标题。
3. 对照片源确认字幕无误，再打开「核对字幕」的详情，点「标为完成」。确认这项工作的状态变为「已完成」。「全片试放」仍需你安排和执行。

**录入顺序不会建立前置关系。** 如果想让清单提示何时能试放，可在电脑另开[影展练习工作区](../../docs/first-project.md#看见依赖的影响)，把「核对字幕」设为「全片试放」的前置。完成字幕核对后，试放从受阻变为就绪。[撤回这一次完成](../../docs/first-project.md#撤回一次完成)后，试放再次受阻。要让外部 Agent 协助，请看 [Linux 上的委派与复核](../../docs/human-led-work.md)。手机不会启动电脑上的 Agent。

<a name="从正式版-0120-更新"></a>
<a name="从正式版-0120-或-0130-更新"></a>

<a name="从正式版-012001300140-或-0150-更新"></a>

## 从正式版 0.12.0 至 0.17.1 更新

1. 在原工作区核对待查请求和实际工作。结果不明时不要重交。核对完毕后先[导出独立备份](#备份与恢复)。
2. 退出旧应用，用已核对的同包名、同签名 APK 直接覆盖安装，旧版版本码为 5 至 11，本版为 12。
3. 重新打开，核对原有工作、完成记录和日程。旧计划先重新审阅，再决定是否确认。0.12.0 从 IPC 12 升到 13，从 0.13.0 起沿用 IPC 13。原有 SQLite 工作区可以直接使用，无需转换、导入或新建。

如果更新后出现首次创建提示或提示工作区已变化，保留原应用和数据，核对包名、Android 用户及安装来源。**不要创建空库或用备份覆盖原目录。**

## 从其他旧应用迁入

**不要用旧原生版或旧预览版的「确认结果」查询回执。** 这个操作可能重新发送原请求。保留请求原文，核对实际工作。未查到回执时，结果仍然未知。

- **同包名的原生版 0.1.0、0.2.0 或 0.2.1** 可以覆盖更新。首次打开时在「核对旧版工作区」查看来源、工作数量和待查请求。有旧记录时，再对照工作区编号和原世代。无法确定就选「稍后核对」。核对无误后点「确认使用副本」。
- **独立预览版 `.preview`** 先选好要带走的副本，保留草稿和其他副本。迁出工具只读取当前选择，更新后不能再切换。
- **Desktop Lab `.desktop.lab`** 先在原应用核对未决请求。

预览版和 Lab 分别按[历史迁出步骤](https://github.com/MCB-SMART-BOY/mcbtodo/blob/6d09deb18de72a7885cbd39c35484eeef912dc16/apps/android/README.md#从独立测试包迁入)使用[对应的迁出工具](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.12.0)。迁出成功后，预览版显示工作数量和 SHA-256，Lab 只显示 SHA-256。另行记下这些信息。在尚未新建工作区的正式版里选「导入工作区」，核对来源和摘要。来自预览版的副本还要核对工作数量和待查请求。确认无误后再启用副本。

如果手里只有旧版「导出完整备份」得到的 `mcbtodo-android.tar`，请先读[旧版普通备份恢复步骤](https://github.com/MCB-SMART-BOY/mcbtodo/blob/6d09deb18de72a7885cbd39c35484eeef912dc16/apps/android/README.md#旧原生应用与普通备份)。正式版不能直接导入这种文件。

## 备份与恢复

**备份未加密，最大 256 MiB。** 其中有工作、资源、回执和迁移记录，可能含请求原文。保存在可信的私有位置，留意文件提供方的同步设置。未提交的草稿、应用设置和设备登录文件不在备份中。先保存编辑，备份期间新增的工作可能未被收录。

1. 以本机工作区所有者身份，在「工作项」右上角点「…」→「备份本机工作区…」→「选择保存位置」。在系统文件选择器里新建 `mcbtodo-backup.tar`。
2. 看到「已回读并核对备份」后，另行记下工作数量和 SHA-256。仅看到文件名还不能确认成功。
3. 在新设备的首次启动页点「导入工作区」，选择备份文件。在「核对导入副本」中确认来源为「正式版备份」，对照第 2 步记下的工作数量和 SHA-256。两项中有一项不符就停止恢复。
4. 导入页还会显示工作区编号、原世代、工作区版本和新世代。备份成功页没有这些信息。如果以前记下过编号、原世代或版本，再逐项对照。拿不准就点「稍后核对」，核对无误再点「确认使用副本」。
5. 副本保留工作区编号，产生新世代，旧会话凭据失效。重启应用，复查工作、资源和历史回执。保留原设备和备份，确定以后在哪份工作区继续写入。

| 看到的结果 | 怎么处理 |
| --- | --- |
| 工作区正忙或有待查写入 | 等当前操作结束。若写入结果未知，回原工作区核对请求回执和工作内容，别重复提交。 |
| 未写入备份内容 | 系统可能已创建空文件。检查权限和空间，另选新文件。 |
| 写入结果未核验、文件回读不符 | 保留原库，不用这个文件恢复。检查存储位置后另建文件备份。 |
| 已回读并核对备份，同时提示临时文件待清理 | 备份仍然有效。保留摘要，无需重做。 |
| 工作区不可读或身份核对失败 | 保留应用与数据，核对当前工作区和本机管理权限。 |

## 开发与验证

[本机工作区与故障处理](../android-owner/README.md) · [构建 GPUI 宿主](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/android-v0.17.2/android/BUILD.md) · [隔离设备验收](../../docs/android-device.md)

### 构建旧预览版迁出工具

以下命令只构建独立预览版 `io.github.mcbsmartboy.mcbtodo.preview` 的迁出工具。正式 GPUI 工作台和 Desktop Lab 的构建入口见 [Desktop 的 Android 构建说明](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/android-v0.17.2/android/BUILD.md)。

日常使用请[下载正式版 0.17.2](#核对安装包)。要迁出旧数据，请先[辨认原应用](#从其他旧应用迁入)，从 [android-v0.12.0 发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.12.0)选择对应的迁出工具。更新要求包名和签名与原安装一致。若系统要求卸载，请停止并保留原数据。

从 mcbtodo 仓库根目录运行。进入 `apps/android/native` 后，`cargo xtask` 调用这个独立工作区的 [`mcbtodo-mobile-xtask`](native/xtask/src/main.rs)。使用最新 Rust stable、rustfmt 和 Clippy。主机测试无需 Android SDK 或设备。

```sh
(
  set -eu
  cd apps/android/native
  cargo xtask --help
  cargo xtask verify
  cargo test --locked -p mcbtodo-preview
)
```

帮助列出 `verify`、`low-space`、`apk` 和 `check-apk`。`verify` 对移动核心、DEX 回调生成器和 xtask 运行格式检查、Clippy 和测试，另测 DEX 的全部特性。它不测试 [`mcbtodo-preview`](native/preview)，也不生成 APK。最后一条命令单独测试迁出工具。低空间与本机工作区测试见[主机验证](../android-owner/README.md#主机验证)。

在 Linux x86_64 上打包还需 `unzip`、`readelf`、`sha256sum` 和 Rust 目标 `aarch64-linux-android`、`x86_64-linux-android`。将 `ANDROID_HOME` 设为 Android SDK 根目录，确认其中有 `platforms/android-37.0/android.jar`、`build-tools/37.0.0` 和 `ndk/30.0.16248370`。若工具装在别处，用 `MCBTODO_BUILD_TOOLS` 指定 Build Tools 目录，用 `ANDROID_NDK_HOME` 指定 NDK 目录。

```sh
(
  set -eu
  cd apps/android/native
  tools="${MCBTODO_BUILD_TOOLS-$ANDROID_HOME/build-tools/37.0.0}"
  out=$(mktemp -d)
  printf '输出目录 %s\n' "$out"
  cargo xtask apk "$ANDROID_HOME" "$out"
  (cd "$out" && sha256sum -c unsigned.sha256)
  cargo xtask check-apk "$tools" "$out/app-preview-unsigned.apk"
)
```

[`apk`](native/xtask/src/android.rs) 构建两种架构并自动检查。成功后，输出目录中有 `app-preview-unsigned.apk`、`output-metadata.json` 和 `unsigned.sha256`。前两个文件的摘要都应通过。保留原文件名和同目录的元数据，才能用 `check-apk` 单独复查包名、版本、权限、DEX、原生库和对齐。应看到 `Checked io.github.mcbsmartboy.mcbtodo.preview 0.3.0-migration.1 (5)`，并等命令成功退出。

**这是未签名的迁出工具。** `check-apk` 成功后会重写 `unsigned.sha256`，不会验证签名。摘要不符时停止，保留原文件和原摘要。不要用自建包替换手机上的应用或随正式版分发。
