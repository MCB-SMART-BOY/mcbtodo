# mcbtodo 0.5.0 · Scope 工作台与多平台发行

## 下载前先选平台

在 [GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.5.0) 下载对应文件和同名的 `.sha256`。x86_64、amd64、x64 对应 64 位 Intel 或 AMD，aarch64、arm64 对应 64 位 ARM。以下文件不适用于 32 位系统。

| 使用环境 | 发行文件或安装入口 | 内容 |
| --- | --- | --- |
| Arch 系 | AUR 的 `mcbtodo-bin` 或 `mcbtodo` | 预编译或本机编译，二选一 |
| Debian、Ubuntu 系 | `mcbtodo_0.5.0-1_{amd64,arm64}.deb` | 桌面及终端套件 |
| Fedora 等 RPM 系 | `mcbtodo-0.5.0-1.{x86_64,aarch64}.rpm` | 桌面及终端套件 |
| 其他 glibc Linux | `mcbtodo-desktop-linux-{x86_64,aarch64}.tar.gz` | 桌面及终端套件，可解压试用 |
| Linux 终端或服务器 | `mcbtodo-linux-{x86_64,aarch64}.tar.gz` | 两个命令入口、Daemon 和 Worker |
| macOS | `mcbtodo-cli-macos-{aarch64,x86_64}.tar.gz` | Apple Silicon 或 Intel 原生离线终端和示例 |
| Windows | `mcbtodo-cli-windows-{x86_64,aarch64}.zip` | x64 或 ARM64 原生离线终端和示例 |
| 从源码构建 | `mcbtodo-0.5.0-source.tar.gz` | 两个 Cargo 工作区、锁文件、许可及桌面入口 |

Linux 预编译包使用 Ubuntu 24.04 构建。桌面需要兼容的系统库、Vulkan 驱动和字体，建议使用 glibc 2.39 或更新版本。请让包管理器检查本机依赖。旧发行版和 musl 系统未验证。DEB 和 RPM 通过发行页提供，未加入系统软件源。macOS 和 Windows 下载包未做发行商代码签名或公证。

## Linux 工作台

- 左上角的标志回到根范围的今日手账。顶栏的手账、日程、工作项、关系图、画布保留当前位置。左下角和右下角分别收放同侧面板。
- 每个范围可按日、周、月、年记录、计划和复盘。从手账提取工作会保留原文，每次确认都会创建新工作，暂不支持整笔撤销。
- 拖动工作到空闲时段可直接保存和撤销。遇到重叠时先选择其他时间，或核对后确认。多项变更可在当前位置逐条调整和采纳。
- 独立会话可选本机记录、OpenCode 或 Codex。外部客户端、模型和账户需自行配置。连接不会自动授予工具执行权限。

从应用菜单打开桌面，或在解开的桌面归档中运行 `./usr/bin/mcbtodo-gui --setup`。保持五个程序在同一目录。可以随窗口启动临时服务，长期共用时再启用 systemd 用户单元。解压到非系统目录时不要直接安装指向 `/usr/bin` 的菜单和服务文件。

## macOS 与 Windows

解压进入包含 `README.md` 的目录。macOS 运行 `./mcb --vault example --timezone Asia/Shanghai outline`，Windows 在 PowerShell 运行 `.\mcb.exe --vault example --timezone Asia/Shanghai outline`。可以离线查看 Markdown 工作区和日历。两个平台的归档均不含 Linux 的常驻服务、Worker 和图形工作台。Windows 不提供 SQLite 工作区。完整桌面移植见 [#27](https://github.com/MCB-SMART-BOY/mcbtodo/issues/27)。

## 升级与回退

1. 退出旧客户端、停止自动化和正在运行的旧服务，按[迁移手册](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.5.0/docs/migration.md)备份并校验完整工作区。保留原库和原版本，避免只复制数据库或删除 WAL。
2. 同时升级所有程序。0.4.1 现行单根可从工作区选择器打开。0.3.1 旧单根须先转换到新目录。Markdown 工作区继续使用独立入口。
3. 用 `mcb doctor --json` 核对当前程序与工作区，确认工作和手账后再恢复自动化。需要回退时停止新版，使用保留的原版本和原始副本。新提交不会自动同步到备份。

详见[桌面操作](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.5.0/docs/gui-daily.md)、[安装说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.5.0/distro/README.md)与[服务配置](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.5.0/deploy/systemd/README.md)。
