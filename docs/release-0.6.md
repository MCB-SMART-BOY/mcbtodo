# mcbtodo 0.6.0 · 会话设置、模型服务与范围授权

在 Linux 桌面按 `Ctrl+,` 打开设置，按 `Ctrl+F` 搜索功能、模型或本机服务。按 Esc 回到原来的工作或会话。

- **选择模型。** 在「模型与连接」核对已有的 OpenCode 和 Codex 配置，或添加具名本机服务。保存服务、设为默认和连接当前对话分别操作。输入框旁可用 `Ctrl+Shift+M` 快速选模型，保留未发送的草稿。
- **阅读和输入。** 对话显示双方消息、回复来源、格式化文本与工具结果。「会话」可逐项调整发送键、工具展开和上下文侧栏。各项显示继承来源，支持恢复继承。
- **限制分享。** 发送、附加工作、保存建议为共享草稿和工具请求可分别限制。关闭附件后，OpenCode 和 Codex 使用独立上下文。重新允许后可继续原对话。已发送的内容无法追回。
- **审阅授权。** 工作区所有者可为当前范围的已有成员授予或撤销权限。成员可核对自己的授权来源。工作区在确认前发生变化时需要重新核对。创建成员与签发会话仍使用 CLI。详见[权限说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.6.0/docs/scope-shell.md)。

## 升级与回退

1. 退出客户端、停止旧服务和自动化。按[备份与迁移](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.6.0/docs/migration.md)核对完整工作区。需要保留本机对话时，另行私下备份 `~/.mcbtodo/state/chats-*.json`。不要只复制工作区数据库或删除 WAL。
2. Linux 用户请整套更新客户端、Daemon 和 Worker。0.5.0 单根工作区可继续使用。0.3.1 旧单根需要转换到新目录。新版会话记录含模型提示，旧客户端可能无法读取。回退前停止所有新版程序，恢复原版和原有副本。新写入不会自动回到旧副本。
3. 旧版单连接选择不会自动导入。升级后请在「模型与连接」重新核对默认值、接收方和服务地址。重启后需要主动连接。个人凭据由原程序管理，远程配置检查不验证实际推理。使用已有配置时禁用命令工具。设备上的限制只作用于对应用户、工作区世代与范围的 Scope Shell，不限制单独运行的 MCP 或自定义程序内部行为。
4. 先用 `mcb doctor --json` 核对程序和服务，再打开工作台检查数据和授权。设备上的偏好、连接和会话不随工作区备份迁移。恢复到新世代后请重新确认本机限制。

## 下载前先选平台

在 [GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.6.0) 下载对应文件和同名的 `.sha256`。x86_64、amd64、x64 对应 64 位 Intel 或 AMD，aarch64、arm64 对应 64 位 ARM。以下文件不适用于 32 位系统。

| 使用环境 | 发行文件或安装入口 | 内容 |
| --- | --- | --- |
| Arch 系 | AUR 的 `mcbtodo-bin` 或 `mcbtodo` | 预编译或本机编译，二选一 |
| Debian、Ubuntu 系 | `mcbtodo_0.6.0-1_{amd64,arm64}.deb` | 桌面及终端套件 |
| Fedora 等 RPM 系 | `mcbtodo-0.6.0-1.{x86_64,aarch64}.rpm` | 桌面及终端套件 |
| 其他 glibc Linux | `mcbtodo-desktop-linux-{x86_64,aarch64}.tar.gz` | 桌面及终端套件，可解压试用 |
| Linux 终端或服务器 | `mcbtodo-linux-{x86_64,aarch64}.tar.gz` | 两个命令入口、Daemon 和 Worker |
| macOS | `mcbtodo-cli-macos-{aarch64,x86_64}.tar.gz` | Apple Silicon 或 Intel 原生离线终端和示例 |
| Windows | `mcbtodo-cli-windows-{x86_64,aarch64}.zip` | x64 或 ARM64 原生离线终端和示例 |
| 从源码构建 | `mcbtodo-0.6.0-source.tar.gz` | 两个 Cargo 工作区、锁文件、许可及桌面入口 |

Linux 预编译包使用 Ubuntu 24.04 构建。桌面需要兼容的系统库、Vulkan 驱动和字体，建议使用 glibc 2.39 或更新版本。请让包管理器检查本机依赖。旧发行版和 musl 系统未验证。DEB 和 RPM 通过发行页提供，未加入系统软件源。macOS 和 Windows 下载包未做发行商代码签名或公证。

## macOS 与 Windows

解压进入包含 `README.md` 的目录。macOS 运行 `./mcb --vault example --timezone Asia/Shanghai outline`，Windows 在 PowerShell 运行 `.\mcb.exe --vault example --timezone Asia/Shanghai outline`。可以离线查看 Markdown 工作区和日历。两个平台的归档均不含 Linux 的常驻服务、Worker 和图形工作台。Windows 不提供 SQLite 工作区。完整桌面移植见 [#27](https://github.com/MCB-SMART-BOY/mcbtodo/issues/27)。

详见[桌面操作](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.6.0/docs/gui-daily.md)、[安装说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.6.0/distro/README.md)与[服务配置](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.6.0/deploy/systemd/README.md)。
