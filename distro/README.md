# 安装、打包与发行

## 安装 0.9.1 核心

[0.9.1 核心和 SDK 0.10.1](https://github.com/MCB-SMART-BOY/mcbtodo/releases) · [系统包工作流](https://github.com/MCB-SMART-BOY/mcbtodo/actions/workflows/suite.yml) · [独立桌面发行](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases) · [版本检查、升级与回退](../docs/release-0.9.0.md) · [English quick start](../README.md#english-quick-start)

**Desktop 0.10.1 使用 SDK 0.10.1，要求工作区 IPC 5。** 核心可独立升级。通过 `mcbtodo --build-info` 和 `mcbtodo-desktop --build-info` 核对 `workspace_ipc`，见[版本规则](../docs/release-0.9.0.md#版本规则)。

在仓库根目录运行 `cargo build --locked --release -p mcbtodo --bin mcbtodo`，或用 `cargo install --locked --version '=0.9.1' mcbtodo` 从 crates.io 安装核心。Linux 的 CLI、TUI、MCP、后台服务和按需启动的 Worker 共享同一份 `mcbtodo`。用 `mcbtodo serve` 启动前台服务。对固定路径的用户安装，可用 `mcbtodo service install` 生成 systemd 用户单元。单元名仍为 `mcbtodo-daemon.service`。升级前先停止旧服务，检查并保留自定义单元，核对[用户服务与终端路径](../deploy/systemd/README.md)。

Linux 终端归档和 Nix 配方只安装一个核心程序 `mcbtodo`。独立桌面归档只安装 `mcbtodo-desktop`。组合归档提供两个程序。DEB、RPM 与 Arch 分别管理核心和桌面。系统包的服务启动命令为 `/usr/bin/mcbtodo serve`，Nix 使用该次构建的 store 路径。macOS 和 Windows 核心包中的 `mcbtodo` 和 `mcbtodo.exe` 同时提供离线终端与桌面所需的 SQLite 子进程。

### 选择安装包

在[核心发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases)和[桌面发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)选择同一平台、架构和契约的文件。按发行说明中的 SHA-256 核对安装器，按同名的 `.sha256` 核对归档。使用 Windows 默认安装或 Android 预览时只需下载一个文件。

| 需求 | 发行文件与使用方式 |
| --- | --- |
| 只安装终端和服务 | `mcbtodo-linux-<架构>.tar.gz` 带有核心、用户服务单元和许可文件。 |
| 开发自有客户端 | `mcbtodo-client-<版本>.tar.gz` 提供 Rust SDK 源码，按[客户端说明](../crates/client/README.md)接入服务。 |
| 独立构建桌面端 | 解压[桌面仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 发布的 `mcbtodo-desktop-<桌面版本>-source.tar.gz`，在其根目录运行 `cargo build --locked`，由 crates.io 提供 `mcbtodo-client`。 |
| 单独安装桌面端 | `mcbtodo-desktop-linux-<架构>.tar.gz` 可连接与包内 `usr/share/doc/mcbtodo-desktop/requires.json` 匹配的服务。首次建库或自行启动服务时另备核心程序。 |
| 单独管理系统包 | 核心拥有命令行和用户服务。桌面拥有图形程序、入口和图标。桌面依赖核心提供的 `mcbtodo-workspace-ipc-5`，核心不依赖桌面 |
| 解压同一套程序 | `mcbtodo-suite-core-0.9.1-desktop-0.10.1-linux-<架构>.tar.gz`，仅供独立目录使用 |

**区分发行来源。** 核心仓库的[原始 v0.7.0 资产](#v070)保持不变。下载该批文件时使用其 `provenance-linux-<架构>.json` 和 `compatibility-linux-<架构>.json`。桌面拆分后，从各自的发布页核对仓库、标签、提交、平台、协议、构建配置以及程序和归档的 SHA-256。同名、同版本的文件也要核对来源。

| 拆分后的发行件 | 来源清单 |
| --- | --- |
| 核心和 SDK | `provenance-<系统>-<架构>.json`，Linux 包含 SDK 版本和 IPC 信息 |
| 桌面 | `provenance-desktop-<系统>-<架构>.json`，声明所用 SDK 和 IPC |
| 核心 DEB、RPM | `provenance-core-packages-linux-<架构>.json`，保留核心来源及系统包摘要 |
| Linux 组合归档 | `provenance-suite-core-<核心版本>-desktop-<桌面版本>-linux-<架构>.json`，保留两份完整输入清单及归档摘要 |

组合包在 `/usr/share/doc/mcbtodo/version` 记录核心版本。不同宿主构建的 glibc 下限可能不同。用 `dpkg-deb -f 文件.deb Depends` 或 `rpm -qpR 文件.rpm` 核对实际依赖，交给目标系统的包管理器解析。需要支持旧发行版时在相应的基线系统重新构建。

从 0.6.0 升级前，退出旧桌面和旧服务，备份工作区，保留旧包、摘要和用户自定义单元。升级后核对终端脚本和菜单分别调用 `mcbtodo` 和 `mcbtodo-desktop`，旧的 `mcbtodo-daemon`、`mcbtodo-worker` 已退出并从旧安装目录移除。确认生效单元调用新核心。仅在没有新增写入时成套恢复切换前的快照和程序。已有新提交时禁止降级，保留数据并用当前版本恢复。手动解压时为每个版本使用空目录。

### 按平台安装
下表以核心 0.9.1 和 Desktop 0.10.1 为例。


| 平台 | 下载或安装 |
| --- | --- |
| Arch Linux | [核心源码或预编译配方](aur/README.md)与[桌面配方](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/distro/aur)独立生成，安装前核对实际包版本 |
| Debian、Ubuntu | `sudo apt install ./mcbtodo_0.9.1-1_amd64.deb`。AArch64 改用 `arm64` |
| RPM 发行版 | `sudo dnf install ./mcbtodo-0.9.1-1.x86_64.rpm`。ARM64 使用 `aarch64` |
| 多用户 Nix | 用 [Nix 配方](nix/README.md)从本次发行源码构建核心 |
| 其他 Linux | 按 `uname -m` 选择 `x86_64` 或 `aarch64`，参见[独立目录试用](../docs/release-0.7.md#在独立目录试用) |
| macOS | `mcbtodo-cli-macos-<架构>.tar.gz` 和 `mcbtodo-desktop-macos-<架构>.tar.gz` |
| Windows | [Desktop MSI](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases) 默认包含私有核心。[独立核心安装选项与 WinGet 本地清单](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/distro/windows) |
| Android 预览 | [离线客户端](../apps/android/README.md) 的一个 APK 同时支持 ARM64 与 x86_64。仅限试用，卸载将删除应用数据 |
| Windows 便携版 | `mcbtodo-cli-windows-<架构>.zip` 和 `mcbtodo-desktop-windows-<架构>.zip` |

macOS 和 Windows 便携版请按处理器选择 `aarch64` 或 `x86_64`，再按[启动与退出](../docs/release-0.9.0.md#启动与退出)放置两个程序。Windows 的 SQLite 工作区必须使用本地 NTFS 卷。

只要工作区契约不变，核心与桌面都可单独升级。仅卸载桌面使用 `sudo apt remove mcbtodo-desktop` 或 `sudo dnf remove mcbtodo-desktop`，核对事务清单保留核心。桌面仍在使用时，包管理器会阻止破坏依赖的事务或要求一并移除桌面。若切换到新协议，请同时安装两份匹配的包。移除核心前退出服务。用户工作区始终由用户管理。

试用 Linux 核心时，从[发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases)下载对应归档和同名 `.sha256` 文件，核对来源后在下载目录运行。以下命令将程序解压到临时目录，仅查看版本和帮助。

```sh
archive="mcbtodo-linux-$(uname -m).tar.gz"
sha256sum -c "$archive.sha256" || exit 1
prefix=$(mktemp -d "$HOME/mcbtodo-trial.XXXXXXXX") || exit 1
tar -xzf "$archive" -C "$prefix" || exit 1
"$prefix/usr/bin/mcbtodo" --version
"$prefix/usr/bin/mcbtodo" help today
```

长期使用时请选固定路径。归档自带的用户单元调用 `/usr/bin/mcbtodo serve`。手动安装到其他目录需要按[服务路径说明](../deploy/systemd/README.md)生成并检查单元。

## Release source

以下是拆分后的流程。核心和桌面各自从干净的版本标签独立构建。确认 GitHub 上的提交与本地 HEAD 一致。在 Linux 的 x86_64 和 AArch64 主机上分别执行[发布准备](../.github/workflows/release-preparation.yml)和 [CI](../.github/workflows/ci.yml)。以下命令只验证并生成文件，不会上传。请为每次正式发行指定尚不存在的输出目录。

```sh
cargo xtask publish-plan
cargo xtask crate-check --publish-dry-run
cargo xtask source-archive --out-dir target/source
cargo xtask linux-dist --out-dir target/dist
(cd target/source && sha256sum -c ./*.sha256)
(cd target/dist && sha256sum -c ./*.sha256)
```

- `crate-check` 用锁定依赖打包、解包编译，检查实际归档的来源提交与许可文件。加 `--publish-dry-run` 预演发布，单独复查已有归档用 `verify-crate-packages`。
- `source-archive` 从核心标签提交导出核心、SDK 示例、构建输入、锁文件、服务单元、许可与第三方声明。GitHub 自动生成的源码包还包含回归输入等材料，二者的校验值不能混用。
- `linux-dist` 从源码构建核心，验证沙箱和解包后的 SDK 消费程序，生成核心归档、SDK 归档、来源清单与校验文件。安装依赖见[发行工作流](../.github/workflows/release-preparation.yml)。标签创建前可用 `cargo xtask linux-dist --check` 在干净提交上完成同样的演练，结束时丢弃临时包。开发中可运行 `cargo xtask release-check --sandbox --out-dir target/rehearsal` 单独复测核心。用 `cargo xtask smoke --bin-dir DIR` 可以演练已有程序。核心正式打包不接收外部程序目录。
- [Nix 检查](nix/README.md)单独验证核心与隔离工作流。在 macOS 和 Windows 上分别用 `cargo xtask portable-dist --out-dir target/dist` 构建并验证配套核心。另在原生环境运行[SDK 工作区测试](../docs/client-sdk.md#验证与切换)。标签创建前可用 `cargo xtask portable-dist --check` 演练。归档名和真实二进制的架构必须一致。

### Linux 组合包

在主分支运行 [Linux system packages](../.github/workflows/suite.yml)，`core_tag` 选含完整来源清单的正式核心标签。只填核心标签即可生成核心系统包。可选的 `desktop_tag` 指定已发布桌面。工作流读取两仓的正式资产，核对仓库、标签提交、架构、构建配置、归档和二进制摘要、IPC 与运行要求。核心内置 SDK 版本从该标签的锁文件读取。桌面 SDK 按独立桌面发行源码的 crates.io 锁文件、清单和程序自报信息核对。桌面和 SDK 保持相同的主版本与中版本，补丁版本各自推进。连接时只比较工作区契约，核心及其内置 SDK 允许与桌面所用构建不同。

下方使用工作区 IPC 5 的两份补丁发行件。仅复验核心时，在检查 target/system 后即可停止。

本地复验请使用本机架构的 Linux 环境，安装 dpkg-dev、rpm、rpm2cpio、cpio、libarchive-tools 和 desktop-file-utils。核心仓库需有对应标签，以下输出目录应尚不存在。

```sh
arch=$(uname -m)
desktop=MCB-SMART-BOY/mcbtodo-desktop
gh release download v0.9.1 -R MCB-SMART-BOY/mcbtodo -D target/core \
  -p "mcbtodo-linux-$arch.tar.gz*" -p "provenance-linux-$arch.json*"
cargo xtask core-packages --core-tag v0.9.1 --core-dir target/core --out-dir target/system
(cd target/system && sha256sum -c ./*.sha256)
gh release download v0.10.1 -R "$desktop" -D target/desktop \
  -p "mcbtodo-desktop-0.10.1-source.tar.gz*" -p "mcbtodo-desktop-linux-$arch.tar.gz*" -p "provenance-desktop-linux-$arch.json*"
commit=$(gh api "repos/$desktop/commits/refs/tags/v0.10.1" --jq .sha)
cargo xtask suite-dist --core-tag v0.9.1 --core-dir target/core \
  --desktop-tag v0.10.1 --desktop-commit "$commit" --desktop-dir target/desktop --out-dir target/suite
(cd target/suite && sha256sum -c ./*.sha256)
```

配对验收额外下载桌面系统包和源码，核对来源清单，运行该桌面版本自己的跨客户端窗口测试。用 `cargo xtask core-upgrade-fixture` 在隔离目录构建高一个补丁版本的核心，使用未更换的 SDK 和单独构建的新桌面在临时包数据库中检验双方独立升级、重装、拒绝不匹配的核心以及工作区数据保留。测试构建不发布。两架构的正式归档和独立核心系统包输出为 Actions 产物。完整图形回归和桌面系统包由[桌面仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)发布和维护。核心 [Arch 配方](aur/README.md)直接固定核心来源。

[发布流程](../.agents/workflows/release.md)要求检查内容、授权和依赖顺序。`publish-plan` 仅打印顺序，允许在开发目录预查。实际上传前核对版本、标签和 registry 状态，取得授权后逐包执行 `cargo publish --locked -p NAME`。结果不明时先核实线上版本，确认依赖已经可解析，再用 `cargo xtask publish-plan --from NAME` 检查剩余顺序。`mcbtodo-xtask` 留在仓库内。

## 如何看下方记录

历史标签和摘要只对应同版本资产。0.2.0 和 0.2.2 是候选标签。

## Release status

### v0.9.1

[分片与多页上限、依赖通知和数据库初始化](../docs/release-0.9.1.md)。

### v0.9.0

[执行记录、协作和工作区 IPC 5](../docs/release-0.9.0.md)。

### v0.8.0

[单独升级核心与工作区 IPC 4](../docs/release-0.8.0.md)。

### v0.7.5

[跨平台 SQLite 桌面、SDK 0.8.4 配对与限制](../docs/release-0.7.5.md)。发布状态以两个仓库对应版本的发行页为准。

### v0.7.4

[依赖更新、跨版本回放与 SDK 0.8.3 配对](../docs/release-0.7.4.md)。

### v0.7.3

[投影重建、SDK 0.8.2 配对与回退](../docs/release-0.7.3.md)。

### v0.7.2

[发行说明](../docs/release-0.7.2.md)介绍外部任务图的严格检查、事务回滚和工作区升级。核心源码归档名为 `mcbtodo-0.7.2-source.tar.gz`，对应 [0.7.2 核心](https://crates.io/crates/mcbtodo/0.7.2)和 [0.7.2 SDK](https://crates.io/crates/mcbtodo-client/0.7.2)。独立发布的 SDK 0.8.0 采用另外的 Rust 接口。

### v0.7.1

[发行说明](../docs/release-0.7.1.md)记录了图查询、完成前置任务、拒绝过期写入与服务重启的对照。发布到 crates.io 的[核心](https://crates.io/crates/mcbtodo/0.7.1)和[客户端 SDK](https://crates.io/crates/mcbtodo-client/0.7.1)使用同一组工作区版本。核心源码归档名为 `mcbtodo-0.7.1-source.tar.gz`。

### v0.7.0

[发行源码](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/mcbtodo-0.7.0-source.tar.gz)来自 [`2904b26`](https://github.com/MCB-SMART-BOY/mcbtodo/commit/2904b2628d29ace5b6f160ba21410afcb08aed07)，下载后核对[源码 SHA-256](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/mcbtodo-0.7.0-source.tar.gz.sha256)。[发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.0)提供双架构 Linux 核心、独立桌面、组合包、DEB 和 RPM，macOS 和 Windows 离线终端，以及独立桌面和 SDK 示例源码。

[crates.io 核心](https://crates.io/crates/mcbtodo/0.7.0)和[客户端 SDK](https://crates.io/crates/mcbtodo-client/0.7.0)与其余 15 个公开包同版。[Arch 两份配方](aur/README.md#v070)提供完整工作台。[Nix 配方](nix/README.md)从固定发行源码构建核心。

源码包 SHA-256 为 `1f292d6f21e6c4e41f13f0a9c1708c02fabc580a3e2eef1ac88358a3ff2f8f05`。[完整校验表](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/SHA256SUMS)覆盖发行页手工上传的安装件和清单，GitHub 自动生成的仓库快照另计。

[标签提交的 CI](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50662393969)已通过。[首次发行任务](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50662394146)通过了源码、Cargo、Nix、macOS 与 Windows 验证。Linux 两个任务分别因首次窗口超时和离线 systemd 检查共用运行目录失败。[修正后的测试工具](https://github.com/MCB-SMART-BOY/mcbtodo/compare/2904b2628d29ace5b6f160ba21410afcb08aed07...7e6083cb24ec5a160064fc867cf369a2c5908533)只改动了四个测试文件。[Linux 双架构补验](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50664074990)单独检出原标签构建，验证服务、沙箱、真实窗口、升级回退，并在 Ubuntu 和 Fedora 安装及卸载实际包。

[包管理器升级验收](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50666387576)在两种架构上从官方 0.6.0 DEB 和 RPM 升级，核对已安装的两个程序与来源记录的摘要，检查旧程序是否清除，最后卸载。

### v0.6.0

[下载和升级说明](../docs/release-0.6.md)列出平台、备份范围和模型连接的变化。[发行源码](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.6.0/mcbtodo-0.6.0-source.tar.gz)来自 [`e171c42`](https://github.com/MCB-SMART-BOY/mcbtodo/commit/e171c42f5909d81f232d94d6e2127bf6dbf4e484)，SHA-256 为 `9a50aab724bd864e3a9a4a55d3fd16ef04775f00ec0cd4c595c001ec10778150`。可下载[完整校验表](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.6.0/SHA256SUMS)核对 13 个发行文件。

[标签构建](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50625054239)和[同一提交的 CI](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50625054110)通过。Linux 两种架构均逐项比对桌面归档、DEB 和 RPM 内的五个程序、菜单、服务与许可文件。macOS 和 Windows 分别在 Intel/AMD 和 ARM64 环境验证离线终端。Arch 的安装与升级见 [AUR 验证记录](aur/README.md#v060)。

17 个公开包的 crates.io 索引摘要和归档内的提交号均已核对。从 crates.io 安装三个程序包后，使用四个程序验证日常工作、跨日、重启、重试、撤销、备份恢复、TUI、MCP、Scope 授权与撤权。

### v0.5.0

[下载和升级说明](../docs/release-0.5.md)列出各系统可用的功能。[发行源码](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.5.0/mcbtodo-0.5.0-source.tar.gz)来自 [`a3b7568`](https://github.com/MCB-SMART-BOY/mcbtodo/commit/a3b756839587ed2be497db3d7467a4e54e2e985f)，SHA-256 为 `351dbcb8606bffb7bf851e43a266b8614a5902dde7c88abd98401ef79558ffb1`。桌面归档分别固定在[预编译包配方](aur-bin/PKGBUILD)。[标签构建](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50539105365)和[同一提交的测试](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50539022719)可逐平台查看。

ARM64 在 Ubuntu 24.04.5、Debian 13 和 Fedora 44 容器中分别安装正式 DEB 或 RPM。三套环境均通过日常工作和 11 组 X11 桌面场景。五个程序、服务、菜单和许可文件与同架构桌面归档一致。此次验证未覆盖原生 Wayland 或整机重启。

只用 Linux 终端时可按上面的 Cargo 命令安装。17 个公开包已核对 crates.io 索引和归档摘要。从注册表全新安装后，已用四个程序验证跨日、重启、重试、撤销、备份恢复、TUI、MCP、Scope 授权和撤权。Codex、OpenCode 验证用本机客户端和本地回放的模型应答。

### v0.4.1

[Scope 工作环境与持久对话](../docs/release-0.4.md)使用 [`b4268b2`](https://github.com/MCB-SMART-BOY/mcbtodo/commit/b4268b2a6a3b6b6fc1903a79bcbab496ad56f516) 的源码。自制源码 SHA-256 为 `bf43c58fc2d69f7ee2ae50bf686afdc75bb044d7ceb7d94ccc16a45804b5faef`。旧版单根 SQLite 用户请保留原件，按[一次性升级](../docs/migration.md#升级旧-sqlite-工作区)转换至新目录。0.4.0 仅为预检标签。

### v0.3.1

自制源码对应 [`45dad0e`](https://github.com/MCB-SMART-BOY/mcbtodo/commit/45dad0e838d375777a3901528c33c8388d99f5f0)，SHA-256 为 `f34757880cce325b67904d4a7b333c15e62475f2d0fbe4f570bfbbb1fb662f46`。参见[桌面包实测](aur/README.md#v031)。

[0.3.1 发布说明](../docs/release-0.3.md)包含各渠道的安装范围。Arch 桌面版可从应用菜单连接已有 SQLite 工作区，或确认后在空目录建库。升级前停止旧服务并另存完整数据，保留配套 WAL。

### v0.3.0

[源码提交](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.3.0) 为 `78695e5`。自制源码 SHA-256 为 `00b14d0b2907b4be61b2906ceb83c261d1d1032a6868b7b8a36d3d52222dc396`。从 crates.io 安装三个程序包并用隔离的 HOME 验证了日常工作与多主体协作。[Arch 构建说明](aur/README.md#v030)给出配方与实测范围。

本次包含[单根 SQLite 工作区](../docs/workspace-root.md)、[多客户端共享计划](../docs/workspace-desk.md)和 [Scope Shell](../docs/scope-shell.md)。用同一版本的 CLI、Daemon 和 Worker。构建使用 crates.io 的 Meros，无需相邻检出。

切换前停止服务，保留完整原库和本机状态。已有 Markdown 库可按[原有日常路径](../docs/daily-loop.md)使用。单根需要新空目录，既不会自动导入 Markdown，也不能直接打开上一轮实验 SQLite 库。先在副本上核对工作和计划。出现问题时停止新服务，回到原版本和原始数据。保留新库及其 WAL，切勿将新旧数据库文件混用。

### v0.2.3

The [0.2.3 release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.2.3)
uses commit `7f54327`. It explicitly releases shared Vault locks even when
a child process inherits an open descriptor. Use the same patch version
for the CLI, Daemon and worker. Pause external editors and synchronization
during migration and recovery.

- [Tag CI](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50311712236)
  and [release preparation](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50311712570)
  cover the tagged commit. The v0.2.2 candidate was superseded after a
  fixture check caught a stale snapshot ID. The ID includes the exporter
  version. The current release keeps a single complete snapshot in the valid vectors.
- The release ships the source archive and the Linux x86_64 and aarch64
  archives with individual checksums. The source SHA-256 is
  `61b4d3473e0cb7ac04ed9eb37457f2bb516643f3a9efc53c79fa290af76ead74`.
- [mcbtodo](https://crates.io/crates/mcbtodo/0.2.3) and the other 16
  publishable crates use 0.2.3. The [AUR recipe](aur/README.md#v023-status)
  pins the same source. See the [release notes](../docs/release-0.2.md).

### v0.2.1

The [v0.2.1 release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.2.1)
was published on 2026-12-18 from `407b963` after
[tag CI](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50307031238)
and [package validation and Linux builds](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50307031202).
The v0.2.0 candidate exposed a Windows stack limit during command parsing.
The 0.2.1 release fixed that Windows issue.

- Linux x86_64, Linux aarch64 and the custom source archive each have
  a SHA-256 sidecar. The source SHA-256 is
  `2643a72e88d2e43db22d2dbb048408ee470be738122d525f99fc2443cde52133`.
- All 17 publishable crates are available at 0.2.1, including
  [mcbtodo](https://crates.io/crates/mcbtodo/0.2.1), the client, TUI, plugin
  and Meros adapter. Builds resolve the Meros 0.3 facade with the runtime
  feature from crates.io. See [release inputs](../docs/licensing.md).
- The [AUR package](https://aur.archlinux.org/packages/mcbtodo) was
  `0.2.1-1`. See the [build record](aur/README.md#v021-status).
- The desktop preview remains in a separate workspace in the full checkout.
  See the [release notes](../docs/release-0.2.md) for upgrade precautions.

### v0.1.0

`v0.1.0` was published on 2026-11-23 with the custom source archive and
CI-built Linux x86_64 and aarch64 archives, each with a checksum sidecar.
The custom source archive SHA-256 is
`fb15e9fae29a69b8b6852bb2c05926e718ac01195833ee65be52e8e2fc2ef037`.
See the [v0.1.0 GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.1.0).

Distribution channel checks for `v0.1.0` are dated 2026-11-23.

- The AUR package record lists `mcbtodo 0.1.0-1`. The recorded build
  verification covers AArch64. See the [AUR package](https://aur.archlinux.org/packages/mcbtodo)
  and [build record](aur/README.md#v010-status).
- The recorded crates.io publication covers the 13 publishable packages
  in the `v0.1.0` tag, including `mcbtodo` and `mcbtodo-daemon`.
- The recorded Nix evaluation passed and the build failed Cargo's
  `rust-version` check. NUR and nixpkgs remained pending before submission.
  See [Nix status](nix/README.md#v010-status).
