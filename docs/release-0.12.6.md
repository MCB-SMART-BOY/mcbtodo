# mcbtodo 0.12.6 · 配套发布与升级

本版配套 [Rust SDK 0.17.2](client-sdk.md) 和 [Desktop 0.17.2](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.17.2)。沿用 IPC 13 与 `segments-v2.plan-set-v2.vault-v1.errors-v1`。从 0.12.5 升级时，SQLite 工作区无需转换。

这次补丁调整发行流程。每个仓库会同时创建版本标签和 Android 来源标签。两边都能从发行页末尾的校验清单核对构建来源。应用功能和工作区格式保持不变。维护者可查看[完整发布流程](ship.md)。

## 选择安装包

- **Windows**　[桌面通用 MSIX](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/download/v0.17.2/mcbtodo-desktop-windows.msixbundle) 已含核心。单独使用终端时可选 [CLI 通用 MSIX](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.12.6/mcbtodo-cli-windows.msixbundle)。安装前先按[签名说明](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/v0.17.2/distro/windows/README.md)核对本次构建的自签名证书。上版的证书仅适用于上次签发的安装包。
- **Linux**　优先使用发行版的 DEB、RPM 或 Arch 配方。其他发行版可按[安装指南](../distro/README.md#按平台安装)取同架构的核心与桌面 tar.gz。
- **核对下载**　点发行页末尾的「SHA-256 校验清单」，按文件名查找摘要。脚本可直接读取该页的 `SHA256SUMS.json`。

## 升级和回退

1. 停止写入，按[备份和恢复说明](migration.md)保全工作区，先试恢复并核对工作区身份及最新提交。
2. 更新程序后重新启动工作区服务。用 `mcbtodo --build-info` 和 `mcbtodo-desktop --build-info` 核对两个版本与 IPC。自有客户端可使用 `mcbtodo-client = "=0.17.2"`。导出清单会记录新导出器版本，比较快照时请分别核对清单和实际内容。
3. 如需回退，先核对升级后的写入、未确认的请求和正在运行的服务。保留当前数据和备份，再恢复[上版组合](release-0.12.5.md)。更早的工作区请先查[兼容说明](compatibility.md)。

## Android

Android 0.17.2 的版本码为 12，APK 内置核心。先[导出并核对备份](../apps/android/README.md)，再从[桌面发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.17.2)下载 APK。覆盖升级要求包名与正式签名一致。遇到卸载或降级提示时先停止，保留设备上的原件。
