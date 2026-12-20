# Arch Linux 的 mcbtodo 包

源码包 [mcbtodo](https://aur.archlinux.org/packages/mcbtodo) 用 Cargo 在本机编译。预编译包 [mcbtodo-bin](https://aur.archlinux.org/packages/mcbtodo-bin) 直接安装同一版本的 Linux 组合归档。两个包都面向 `x86_64` 和 `aarch64`，不包含 32 位 x86 或 ARM。以 AUR 条目中的实际版本为准。

- 希望省去 Rust 工具链和编译时间，可以选 `paru -S mcbtodo-bin`。查看[二进制配方](../aur-bin/)。`makepkg` 只下载当前架构的组合归档并核对独立的 SHA-256。下载缓存的文件名带发行版本，升级时不会复用旧包。
- 希望自行编译，可以选 `paru -S mcbtodo`。查看[源码配方](PKGBUILD)和[元数据](.SRCINFO)。
- 两个包安装相同路径，二选一。预编译包提供带版本的 `mcbtodo`，并声明与 `mcbtodo` 冲突。切换前退出旧窗口，停止仍在运行的旧服务，备份完整工作区。由包管理器在同一次安装中处理冲突。不要用强制覆盖混装不同来源的程序。

在 Arch 桌面会话里安装后，从应用菜单打开 mcbtodo。首次确认后建库，详见[桌面入门](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)。安装不会自动启用[登录自启](../../deploy/systemd/README.md)。

**当前开发树的配方。** [源码配方](PKGBUILD)分别固定[核心源码](https://github.com/MCB-SMART-BOY/mcbtodo/releases)和[桌面源码](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)的版本与 SHA-256，分别运行 `cargo build --locked`。桌面从 crates.io 获取精确版本的 `mcbtodo-client`，不使用核心源码目录中的副本。预编译配方使用组合归档。原始核心 `v0.7.0` 的发行文件和线上 AUR 配方保持原样。下面的版本记录对应当时发布的包。

## v0.7.0

`mcbtodo` 和 `mcbtodo-bin` 的 `0.7.0-1` 都安装核心和桌面。预编译包使用 `mcbtodo-suite` 组合归档。单独的桌面归档不含核心与服务单元。

| 路径 | 内容 |
| --- | --- |
| `/usr/bin/mcbtodo` | 终端、后台服务和按需启动的 Worker |
| `/usr/bin/mcbtodo-desktop` | 通过 SDK 连接服务的桌面程序 |
| `/usr/share/applications/mcbtodo.desktop` | 启动 `/usr/bin/mcbtodo-desktop --setup`，另有 `--choose` 动作 |
| `/usr/lib/systemd/user/mcbtodo-daemon.service` | 启动 `/usr/bin/mcbtodo serve` |
| `/usr/share/doc/mcbtodo/version` | 整套程序版本 |
| `/usr/share/licenses/mcbtodo/` | 许可和第三方声明 |

从旧版升级前先看[版本切换步骤](../../docs/release-0.7.md)。更新脚本中的旧命令，检查本机用户单元是否仍指向旧程序。启动服务后运行 `mcbtodo doctor --json` 核对版本与实际路径。要选其他工作区或恢复备份，退出窗口、停止原服务，再运行 `mcbtodo-desktop --choose`。

[x86_64 源码构建](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50662609445)与[预编译包验收](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50666387576)均在独立 Arch 容器中执行。源码配方关闭 GCC LTO，以便 Rust 的链接器处理内置 SQLite。精简镜像的 `NoExtract` 可能跳过 `/usr/share/doc`，排查版本标记时可用 `pacman -Q` 和 `pacman -Qlp 文件名` 区分已安装内容与包内文件。

AArch64 使用独立的 pacman 根目录和用户数据验证安装、从 0.6.0 升级、同版双向切换、无新写入回退，以及 X11 和 Wayland 菜单启动。验证过程中只重启隔离环境内的服务，未重启宿主系统。

## v0.6.0

安装旧版前先核对 `/usr/bin/mcb` 是否已被其他包占用。

| 路径 | 已发布的 0.6.0 内容 |
| --- | --- |
| `/usr/bin/` | `mcb`、`mcbtodo`、`mcbtodo-daemon`、`mcbtodo-worker` |
| `/usr/bin/mcbtodo-gui` | 桌面程序 |
| `/usr/share/applications/mcbtodo.desktop` | 应用菜单入口 |
| `/usr/lib/systemd/user/` | `mcbtodo-daemon.service` |
| `/usr/share/licenses/mcbtodo/` | Apache-2.0 许可，0.3.0 起同时提供第三方声明 |

从 0.5.0 升级前先退出窗口，停用仍在运行的旧服务，备份工作区和本机对话。升级后按 `Ctrl+,` 进入「模型与连接」重新选择服务与模型。旧版单连接选择不会自动导入。间歇使用可由窗口启动临时服务。若 CLI 和桌面使用的版本不一致，先用 `mcb doctor --json` 核对服务路径。详见[升级与回退](../../docs/release-0.6.md#升级与回退)。

在 Arch AArch64 隔离目录中用正式源码构建并安装 `mcbtodo`，用正式桌面归档构建 `mcbtodo-bin` 并从 0.5.0-1 升级。通过桌面文件验证首次启动建库、打开设置与返回工作台。升级后核对工作区身份、提交位置、截止日、会话、完成后的解锁和重启后的附件限制。另在同一测试库先停止 Cargo 安装的服务，再切换到 AUR，核对新服务路径和未变的提交位置。

源码包与预编译包各通过 11 组桌面场景。另用源码包、本机 Codex 和 OpenCode 客户端及本地回放应答验证设置搜索、模型切换、保留草稿、工具审批与撤权。测试使用独立 X11 显示和宿主运行库，未覆盖原生 Wayland、整机重启或在线推理。

## v0.5.0

菜单固定启动 `/usr/bin/mcbtodo-gui --setup`。首次使用可以随窗口启动临时服务。多人或多个客户端共用时，也可连接已启动的同版本常驻服务。从 Cargo 切换到 AUR 后，旧的用户服务仍可能优先启动。请先[检查用户服务和终端路径](../../deploy/systemd/README.md#从-cargo-切换到-aur)，再用 `mcb doctor --json` 核对实际路径和版本。

使用 0.4.1 工作区时，先备份、退出旧程序并停止旧服务，升级整套程序后可直接打开。0.3.1 单根用户须[升级到新目录](../../docs/migration.md#升级旧-sqlite-工作区)。要选其他工作区或恢复备份，先退出窗口、停止原服务，再运行 `mcbtodo-gui --choose`。

在 Arch AArch64 的隔离目录中，用正式源码构建安装包，完成全新安装和从 0.4.1-1 升级。经应用菜单建库、排期、完成、退出和重开，验证历史、工作区身份与时间块保留。完成前置工作后下游解锁，撤销后重新等待。包内程序通过 11 组 GUI 场景。测试复用宿主运行库和独立 X11 显示，未覆盖原生 Wayland 和整机重启。

## v0.4.1

在 Linux AArch64 从[固定源码](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.4.1/mcbtodo-0.4.1-source.tar.gz)构建 0.4.1-1。以独立的包数据库和临时根目录分别安装新包、从 0.3.1-1 升级。通过桌面文件在虚拟 X11 显示中启动，验证建库、安排工作、完成、重开和旧库升级后的工作保留。用包内程序运行 `cargo xtask smoke gui` 的八组场景。该次包测试复用主机依赖，不含原生 Wayland、整机重启和实际用户目录。

## Local checks

精简桌面须同时具备通用界面字体与中文字形。配方指定 `noto-fonts` 和 `noto-fonts-cjk`。缺少前者时，即使已有中文字体，GPUI 也可能在首个窗口显示前报 `failed to resolve font '.SystemUIFont'`。已经安装的旧包可用 `pacman -Q noto-fonts noto-fonts-cjk` 检查。

收齐归档并完成下方的 `--pin` 后，从仓库根目录运行。静态检查需要 Arch 的 `makepkg`，核对两份配方与各自的 `.SRCINFO`、架构、依赖、下载地址、校验值格式、冲突关系和安装入口。`--build` 会在本机架构上分别验证下载内容和打包，两者均保留依赖检查。

```sh
cargo xtask aur
cargo xtask aur --build
```

可用 `SRCDEST` 指向已核对的本地归档目录。预编译包在该目录内使用的缓存文件名为 `mcbtodo-suite-<version>-linux-<arch>.tar.gz`，可用同名软链接指向原归档。`cargo xtask aur --build` 在临时目录中运行 makepkg，避免桌面源码继承上层 Cargo 工作区。默认把成品写到 `target/aur/`，也可用 `PKGDEST` 指定另一个输出目录。自定义 `BUILDDIR` 时请选择 Cargo 工作区外的目录。这样可以在公开上传之前用完全相同的源码包演练构建。使用新标签与新归档，不能覆盖旧资产。

在本机解包后将 `BIN` 设为包内 `usr/bin` 的绝对路径。先用 `cargo xtask smoke gui --bin-dir "$BIN" --gui-binary "$BIN/mcbtodo-desktop"` 在临时 HOME 和独立 X 服务中验证包内程序的首次确认、建库、新建工作、安排、断线重连、完成、重开和恢复。它直接启动窗口程序。再在隔离的 Arch 环境用 `pacman` 安装成品，从实际菜单打开，分别核对 X11 和 Wayland。覆盖全新安装、带旧数据升级和保留原 Markdown 目录，确认重新打开后工作、时间块和提交记录仍在。

更新时先核对[发布记录](../README.md#release-status)，从干净的核心版本标签执行。拆分后需收齐两份源码、两种架构的组合归档、六份来源清单和每份文件的同名 `.sha256`，用 GitHub Release 原始文件名放在同一目录。下表中的 `<arch>` 分别取 `x86_64` 和 `aarch64`。

| 来源 | 文件 |
| --- | --- |
| 核心 | `mcbtodo-<核心版本>-source.tar.gz`、`provenance-linux-<arch>.json` |
| 桌面 | `mcbtodo-desktop-<桌面版本>-source.tar.gz`、`provenance-desktop-linux-<arch>.json` |
| [组合包](../README.md#linux-组合包) | `mcbtodo-suite-linux-<arch>.tar.gz`、`provenance-suite-linux-<arch>.json` |

原始核心 `v0.7.0` 早于拆分，不能用旧清单替代这些输入。

```sh
cargo xtask aur --pin /path/to/release-assets
cargo xtask aur
```

检查[源码模板](PKGBUILD.in)与[预编译模板](../aur-bin/PKGBUILD.in)。服务单元保留原名，启动 `/usr/bin/mcbtodo serve`。

`--pin` 重新生成核心标签源码并比对解压后的 tar 字节。检查两种架构的桌面来源清单是否记录相同的提交和源码摘要，并核对两份锁文件与桌面清单中的 SDK 来源和版本。再逐架构核对组合包的两份输入、平台、构建类型、归档和程序摘要。两种架构的组合归档都要带有匹配当前版本的 `usr/share/doc/mcbtodo/version`，并通过 ELF 头、符号链接、服务、桌面入口和许可文件检查。检查其他架构时只读文件。源码与预编译配方的 `check()` 会在本机运行两个程序的版本查询及 `mcbtodo serve --help`。

收齐两个架构的真实发行文件后，才用 `--pin` 生成两个目录的 `PKGBUILD` 与 `.SRCINFO`。此命令仅修改本地配方。单架构试包可在临时目录复制模板，只保留当前架构的下载项，填入本次归档的真实 SHA-256，放入对应版本的本地 `SRCDEST` 缓存，用 `makepkg --cleanbuild` 验证。提交前检查两个实际软件包的安装路径、SPDX 标识与声明文件，分别向对应 AUR 仓库提交配方及元数据。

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
