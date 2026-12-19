# Arch Linux 的 mcbtodo 包

[AUR 条目](https://aur.archlinux.org/packages/mcbtodo)使用 GitHub Release 同版源码包。先核对 `/usr/bin/mcb` 是否已被其他包占用，审阅 [PKGBUILD](PKGBUILD) 和 [.SRCINFO](.SRCINFO)。在 Arch 桌面会话里安装后，从应用菜单打开 mcbtodo。首次确认后建库，详见[桌面入门](../../docs/gui-daily.md)。升级请先停止旧服务并保留完整数据。安装不会自动启用[登录自启](../../deploy/systemd/README.md)。

| 路径 | 内容 |
| --- | --- |
| `/usr/bin/` | `mcb`、`mcbtodo`、`mcbtodo-daemon`、`mcbtodo-worker` |
| `/usr/bin/mcbtodo-gui` | 桌面程序 |
| `/usr/share/applications/mcbtodo.desktop` | 应用菜单入口 |
| `/usr/lib/systemd/user/` | `mcbtodo-daemon.service` |
| `/usr/share/licenses/mcbtodo/` | Apache-2.0 许可，0.3.0 起同时提供第三方声明 |

**0.3.1 正式包。** 默认桌面入口需要 systemd 用户会话。第一次打开时核对保存位置再创建，已有 SQLite 根会尝试直接连接。从 Cargo 换到 AUR 后若桌面连不上工作区，先[检查用户服务和终端路径](../../deploy/systemd/README.md#从-cargo-切换到-aur)。安装包不会改写用户目录中的旧服务。

**0.4.1。** 菜单固定启动 `/usr/bin/mcbtodo-gui --setup`，避免 PATH 中其他版本抢先启动。界面可按需连接常驻服务，或启动同目录的临时服务。更换工作区前，先退出旧窗口并停止原服务，再用 `mcbtodo-gui --choose` 选择工作区或备份。旧格式升级到新目录，原库保留。遇到问题用 `mcb doctor --json` 检查。配方固定到 [0.4.1](../../docs/release-0.4.md) 的源码与校验和。

## v0.4.1

在 Linux AArch64 从[固定源码](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.4.1/mcbtodo-0.4.1-source.tar.gz)构建 0.4.1-1。以独立的包数据库和临时根目录分别安装新包、从 0.3.1-1 升级。通过桌面文件在虚拟 X11 显示中启动，验证建库、安排工作、完成、重开和旧库升级后的工作保留。用包内程序运行 `cargo xtask smoke gui` 的八组场景。该次包测试复用主机依赖，不含原生 Wayland、整机重启和实际用户目录。

## Local checks

精简桌面须同时具备通用界面字体与中文字形。配方指定 `noto-fonts` 和 `noto-fonts-cjk`。缺少前者时，即使已有中文字体，GPUI 也可能在首个窗口显示前报 `failed to resolve font '.SystemUIFont'`。已经安装的旧包可用 `pacman -Q noto-fonts noto-fonts-cjk` 检查。

从仓库根目录运行。静态检查需要 Arch 的 `makepkg`，核对脚本语法、元数据、配方版本与下载地址、SHA-256 格式以及开发树的菜单和服务启动路径。完整构建还需要 Cargo 和可获取的发布源码，此时 `makepkg` 对下载内容实际计算摘要。

```sh
cargo xtask aur
cargo xtask aur --build
```

可用 `SRCDEST` 指向已核对的自制源码包目录，`PKGDEST` 和 `BUILDDIR` 分别指向检出之外的包输出与临时构建目录。这样可以在公开上传之前用完全相同的源码包演练构建。使用新标签与新归档，不能覆盖旧资产。

先用 `cargo xtask smoke gui` 在临时 HOME 和独立 X 服务中验证开发树的首次确认、建库、新建工作、安排、断线重连、完成、重开和恢复。它直接启动窗口程序。再在隔离的 Arch 环境用 `pacman` 安装成品，从实际菜单打开，分别核对 X11 和 Wayland。覆盖全新安装、带旧数据升级和保留原 Markdown 目录，确认重新打开后工作、时间块和提交记录仍在。

更新时先核对[发布记录](../README.md#release-status)，再修改 `pkgver` 和对应 `mcbtodo-<version>-source.tar.gz` 的 SHA-256。在本目录运行 `makepkg --printsrcinfo > .SRCINFO`，回到仓库根目录复查。核对同名包、安装路径、SPDX 标识和许可文件，再使用 `namcap` 检查实际产物。Arch 的 `pkgctl license check` 使用 Arch Linux Contributors 的 0BSD 模板，仓库配方和辅助文件沿用项目 Apache-2.0。

另用隔离账户复测换安装渠道。让 PATH 优先命中旧桌面程序，验证菜单仍打开随包程序。让旧用户服务占用通信地址，确认桌面说明如何检查服务，保留运行中的进程和原库。退出旧服务、切回随包单元，从菜单冷启动，核对根身份和提交序号不变。

## v0.3.1

[发行源码](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.3.1)包含独立的 GUI 工程、锁文件和桌面入口。Arch 包安装五个程序。Vulkan 驱动由系统提供，首次启动需要 systemd 用户会话。纯终端用户也可以选择 [Linux 归档或 Cargo](../README.md)。

本机 AArch64 从源码归档用 makepkg 构建，解包后核对了全部文件摘要。在隔离的 X11 和嵌套 Wayland 会话里用 GIO 启动实际菜单文件，验证确认建库和进入工作台。在 X11 重新打开同一库，在 Wayland 从已有 Markdown 库旁新建独立根并确认旧文件未变。服务启动请求转给独立的临时 systemd 用户单元，避免操作本机已有服务。未覆盖全新系统安装、x86_64 桌面环境及物理显示器的硬件加速。

另用 `pacman` 在两个隔离目录全新安装 0.3.1-1 和从 0.3.0-1 升级。两组均通过 18 个文件检查。用对应 CLI 建库，预先启动独立临时服务后，在 Xvfb 中经实际菜单文件创建、安排并完成工作。重新启动服务并打开桌面后，完成状态和时间块一致，升级前的工作仍在。本次复用宿主运行库，重启范围为应用和服务。

## v0.3.0

`mcbtodo 0.3.0-1` 的 [PKGBUILD](PKGBUILD) 与 [.SRCINFO](.SRCINFO) 固定到 [v0.3.0 的自制源码包](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.3.0/mcbtodo-0.3.0-source.tar.gz)。该包从 crates.io 获取 Meros，安装四个程序、用户服务单元、LICENSE 与第三方声明。切换前请看[工作区升级说明](../../docs/release-0.3.md)。

在 AArch64 上用 `makepkg` 从该归档编译后，解包核对文件和摘要，使用包内程序运行日常流程、两日工作区、Scope Shell、MCP 及隔离执行演练。AUR 用户会在本机从源码构建。

## v0.2.3 Status

The [AUR package](https://aur.archlinux.org/packages/mcbtodo) pins the
[0.2.3 release source](../README.md#v023). The AArch64 package passed
workspace, interrupted apply and undo, MCP shared plan and scheduling
checks. The user service and license match the tagged files. Verify
shared library ownership directly on AArch64 when namcap reports missing
libraries for a working binary.

## v0.2.1 Status

`mcbtodo 0.2.1-1` pins the [release source](../README.md#v021). The
AArch64 package built with `makepkg` and passed the packaged workspace,
MCP plan, interrupted commit and undo recovery checks. The four binaries,
service and license were checked in the extracted package. The x86_64
release archive was built and smoke-tested on its native Linux CI runner.
The source hash is recorded in both `PKGBUILD` and `.SRCINFO`.

## v0.1.0 Status

`mcbtodo 0.1.0-1` is published in the AUR. The recipe pins the source
archive SHA-256
`fb15e9fae29a69b8b6852bb2c05926e718ac01195833ee65be52e8e2fc2ef037`.
The archive sidecar, static metadata check, and an AArch64 `makepkg` build
were verified before submission. `namcap` was unavailable and was not run.
