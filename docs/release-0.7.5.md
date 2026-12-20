# mcbtodo 0.7.5 · 在三个系统使用同一个桌面工作台

**Desktop 0.8.1 使用 SDK 0.8.4，要求核心 0.7.5。** Linux、macOS 和 Windows 的 ARM64 与 x86_64 构建使用同一套 GPUI 工作台和 SQLite 工作区。桌面与核心分开发行。各平台的发布状态、可下载文件和校验和以[核心发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases)和[桌面发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)为准。

## 版本配对

| Rust SDK | 所需核心 | 配套桌面或说明 |
| --- | --- | --- |
| 0.8.4 | 0.7.5 | Desktop 0.8.1，见[安装方法](../distro/README.md#按平台安装) |
| 0.8.3 | [0.7.4](release-0.7.4.md) | 保留使用该 SDK 的客户端时，配套保留此核心 |
| 0.8.2 | [0.7.3](release-0.7.3.md) | 同上 |
| 0.8.1 | [0.7.2](release-0.7.2.md) | [Desktop 0.8.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.8.0) |
| 0.8.0 | [0.7.1](release-0.7.1.md) | 旧版 SDK |

运行 `mcbtodo-desktop --build-info` 查看桌面、SDK、所需核心及 IPC 版本。用 `mcbtodo --version` 核对实际核心。连接会校验完整版本号，仅共享 IPC v3 无法保证兼容。0.7.0 至 0.7.4 的 SQLite 工作区无需为本次更新转换格式。

## 启动与退出

- **Linux** 沿用现有工作区服务。CLI、TUI、MCP 和桌面可连接同一个服务。窗口可按需启动配套核心，长期运行可使用 [systemd 用户服务](../deploy/systemd/README.md)。
- **macOS 和 Windows** 分别解压对应系统与架构的两个包。将 `mcbtodo` 放在 `mcbtodo-desktop.app` 旁边，或将 `mcbtodo.exe` 放在 `mcbtodo-desktop.exe` 旁边。也可以把 `MCB_RUNTIME_DIR` 设置为核心程序所在目录的绝对路径。首次试用请选择一个新目录，确认建库后即可进入日程。 Windows 的 SQLite 工作区必须位于本机 NTFS 卷，不能放在网络共享或其他文件系统上。

macOS 和 Windows 上，SDK 启动配套核心子进程，通过私有管道访问 SQLite 工作区。同一个桌面进程中打开同一工作区的多个窗口共享该子进程。其他桌面进程或终端无法接入这条管道。切换进程前先关闭使用该库的全部窗口并等核心退出。

这两个系统不运行 Linux Daemon、Worker 或外部 Agent，也不支持通过桌面升级旧库或恢复备份。Windows 核心没有备份和恢复功能。原有离线 Markdown 示例仍可用终端打开，请勿把示例目录当作空白 SQLite 库。

## 升级核心或 SDK

1. 用原客户端核对未决写入，停写，退出全部客户端与服务。保留原程序、配置和完整工作区。支持备份的环境按[换机手册](migration.md)生成并验证备份。工作区目录副本不能代替已验证的备份，不能把同一库的多个副本并行写入后再合并。
2. 按上表成套切换程序。Linux 重启工作区服务。macOS 和 Windows 重新启动桌面。先核对当前目录、原有日程和工作项，再继续写入。
3. 需要回退时先停写。仅在确认没有新增提交或未决写入时恢复原配套程序和原库。已有新写入或结果不明时保留当前库，先核对回执，避免用旧副本覆盖新数据。

## 验证范围

[核心与 SDK 集成测试](../crates/client/tests/desktop_host.rs)使用临时目录检查建库、窗口间刷新和重启。桌面仓库独立验证命令入口、日程与窗口。编译、解包运行和真实窗口操作需分别确认，具体结果见[核心 CI](https://github.com/MCB-SMART-BOY/mcbtodo/actions)和[桌面 CI](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/actions)中对应提交的记录。
