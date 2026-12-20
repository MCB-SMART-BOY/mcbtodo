# 安装、打包与发行

## 当前开发树

在仓库根目录运行 `cargo build --locked --release -p mcbtodo --bin mcbtodo`，或用 `cargo install --locked --path apps/mcbtodo` 安装。Linux 的 CLI、TUI、MCP、后台服务和按需启动的 Worker 共享同一份 `mcbtodo`。用 `mcbtodo serve` 启动前台服务。对固定路径的用户安装，可用 `mcbtodo service install` 生成 systemd 用户单元。单元名仍为 `mcbtodo-daemon.service`。升级前先停止旧服务，检查并保留自定义单元，核对[用户服务与终端路径](../deploy/systemd/README.md)。

Linux 终端归档和 Nix 配方只安装一个核心程序 `mcbtodo`。独立桌面归档只安装 `mcbtodo-desktop`。组合归档、DEB 与 RPM 同时提供这两个程序。系统包的服务启动命令为 `/usr/bin/mcbtodo serve`，Nix 使用该次构建的 store 路径。macOS 和 Windows 的离线包分别只提供 `mcbtodo` 和 `mcbtodo.exe`，不含 Linux 后台服务。

### 0.7.0 候选包

从 0.6.0 升级时请注意，桌面命令改为 `mcbtodo-desktop`。下载脚本中需要同时安装核心与桌面时，选择 `mcbtodo-suite` 组合归档。旧包名 `mcbtodo-desktop-linux-<架构>.tar.gz` 从本版起只包含桌面端。分开部署方式与[升级步骤](../docs/release-0.7.md)见切换指南。

| 需求 | 发行文件与使用方式 |
| --- | --- |
| 开发自有客户端 | `mcbtodo-client-<版本>.tar.gz` 提供 Rust SDK 源码，按[客户端说明](../crates/client/README.md)接入服务。 |
| 独立构建桌面端 | 解压 `mcbtodo-desktop-<版本>-source.tar.gz`，在新目录按[桌面说明](../desktop/README.md)构建。 |
| 单独安装桌面端 | `mcbtodo-desktop-linux-<架构>.tar.gz` 可连接正在运行的同版服务。首次建库或自行启动服务时另备核心程序。 |
| 一次安装桌面和核心 | `mcbtodo-suite-linux-<架构>.tar.gz`、DEB、RPM 与 Arch 包带有桌面入口、系统用户单元和两份可执行文件。 |

正式构建生成 `provenance-<系统>-<架构>.json`，记录标签、提交、构建配置、程序和发行文件的 SHA-256。用可信发布记录核对这份文件和对应的提交，再用 `compatibility-linux-<架构>.json` 核对组件版本、协议版本与摘要。系统包在 `/usr/share/doc/mcbtodo/version` 记录整套版本。不同宿主构建的 glibc 下限可能不同。用 `dpkg-deb -f 文件.deb Depends` 或 `rpm -qpR 文件.rpm` 核对实际依赖，交给目标系统的包管理器解析。需要支持旧发行版时在相应的基线系统重新构建。

从 0.6.0 升级前，退出旧桌面和旧服务，备份工作区，保留旧包、摘要和用户自定义单元。升级后核对终端脚本和菜单分别调用 `mcbtodo` 和 `mcbtodo-desktop`，旧的 `mcbtodo-daemon`、`mcbtodo-worker` 已退出并从旧安装目录移除。确认生效单元调用新核心。仅在没有新增写入时成套恢复切换前的快照和程序。已有新提交时禁止降级，保留数据并用当前版本恢复。手动解压时为每个版本使用空目录。

## 已发布的 0.6.0

以下下载、Cargo 安装、AUR 配方和校验值对应已发布的多程序版本。开发树的新布局要等下一次发行生成独立归档和摘要。请勿用旧摘要验证自行编译的文件，或将两套程序解压到同一目录。

完整工作台支持 Linux x86_64 和 AArch64。先检查 `command -v mcb`，避免覆盖其他程序。已有安装先看[0.6.0 文件选择和切换条件](../docs/release-0.6.md)。

| 安装来源 | 谁提供服务单元 | 适用情况 |
| --- | --- | --- |
| [AUR 预编译](https://aur.archlinux.org/packages/mcbtodo-bin) 或 [源码](https://aur.archlinux.org/packages/mcbtodo) | Arch 包安装到系统目录 | 从应用菜单打开桌面工作台，也可使用全部终端命令 |
| [GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.6.0) | Linux 归档和系统包自带 | Linux 桌面或终端，macOS 与 Windows 离线终端 |
| [crates.io](https://crates.io/crates/mcbtodo/0.6.0) | 安装后运行 `mcbtodo-daemon install-service` | 使用最新 stable Rust 和 C 工具链编译 |

### Linux distributions

Linux 桌面可选 DEB、RPM 或 `mcbtodo-desktop-linux-` 归档。请先核对 [CPU 与平台对照](../docs/release-0.6.md)。用本机包管理器安装下载的 DEB 或 RPM，或把桌面归档解压到空目录，再进入解压出的文件夹运行 `./usr/bin/mcbtodo-gui --setup`。下例为仅含终端和服务的归档。

从发行页下载与 `uname -m` 匹配的二进制归档和同名 `.sha256` 文件。在下载目录核对摘要，解开到空目录。以下命令只影响当前终端的程序搜索路径。

```sh
archive="mcbtodo-linux-$(uname -m).tar.gz"
sha256sum -c "$archive.sha256"
prefix=$(mktemp -d)
tar -xzf "$archive" -C "$prefix"
export PATH="$prefix/usr/bin:$PATH"
mcb help today
```

临时目录适合试用。长期使用时，选择固定路径或用系统包安装。归档的服务单元引用 `/usr/bin/mcbtodo-daemon`，直接解到别处时先核对路径。[AUR 构建与校验](aur/README.md) · [Linux 安装回放](../evidence/phase8-linux-install/report.md)

### crates.io

```sh
cargo install --locked mcbtodo@0.6.0 mcbtodo-daemon@0.6.0 mcbtodo-worker@0.6.0
```

三个包提供四个程序。`mcb` 和 `mcbtodo` 共用 CLI，Daemon 在同目录查找 Worker。GUI 使用[独立工作区](../docs/gui-daily.md)，从完整标签源码构建。需要桌面时可安装 AUR 包，或下载 GitHub 上含五个程序的 Linux 桌面归档、DEB 或 RPM。

## Release source

正式发行要求干净的检出和准确的版本标签。确认 GitHub 上的提交与本地 HEAD 一致。在 Linux 的 x86_64 和 AArch64 主机上分别执行[发布准备](../.github/workflows/release-preparation.yml)和 [CI](../.github/workflows/ci.yml)。以下命令只验证并生成文件，不会上传。请为每次正式发行指定尚不存在的输出目录。

```sh
cargo xtask publish-plan
cargo package --workspace --locked --exclude mcbtodo-xtask
cargo xtask verify-crate-packages
cargo xtask source-archive --out-dir target/source
cargo xtask linux-dist --out-dir target/dist
(cd target/source && sha256sum -c ./*.sha256)
(cd target/dist && sha256sum -c ./*.sha256)
```

- `verify-crate-packages` 核对上一步 Cargo 生成的实际归档，检查来源提交与许可文件。打包与检查使用同一个 Cargo 目标目录。
- `source-archive` 从标签提交导出核心、桌面、SDK 示例、构建输入、两套工作区锁文件、桌面菜单、许可与第三方声明。GitHub 自动生成的源码包还包含回归输入等材料，二者的校验值不能混用。
- `linux-dist` 从源码构建核心和独立桌面，验证沙箱、窗口和 SDK 消费程序，生成归档、DEB、RPM 与校验文件。安装依赖见[发行工作流](../.github/workflows/release-preparation.yml)。标签创建前可用 `cargo xtask linux-dist --check` 在干净提交上完成同样的演练，结束时丢弃临时包。开发中可运行 `cargo xtask release-check --sandbox --out-dir target/rehearsal` 单独复测核心。用 `cargo xtask smoke --bin-dir DIR` 可以演练已有程序。正式打包不接收外部程序目录。
- [Nix 检查](nix/README.md)单独验证核心与隔离工作流。在 macOS 和 Windows 上分别用 `cargo xtask portable-dist --out-dir target/dist` 构建并验证离线终端。标签创建前可用 `cargo xtask portable-dist --check` 演练。归档名和真实二进制的架构必须一致。
- 收齐同一标签的源码、两份 Linux 组合归档和各自的摘要后，用 `cargo xtask aur --pin /path/to/assets` 生成[两份 AUR 配方](aur/README.md)。检查其他架构的归档时不会运行其中的程序。

[发布流程](../.agents/workflows/release.md)要求检查内容、授权和依赖顺序。`publish-plan` 仅打印顺序，允许在开发目录预查。实际上传前核对版本、标签和 registry 状态，取得授权后逐包执行 `cargo publish --locked -p NAME`。结果不明时先核实线上版本，确认依赖已经可解析，再用 `cargo xtask publish-plan --from NAME` 检查剩余顺序。`mcbtodo-xtask` 留在仓库内。

## 如何看下方记录

历史标签和摘要只对应同版本资产。0.2.0 和 0.2.2 是候选标签。

## Release status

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
