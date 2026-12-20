# mcbtodo 0.7.0 · 安装、升级与回退

**只支持当前契约。** 核心、SDK 消费程序和 GUI 一起切换。拒绝旧协议，不协商降级，不维护两套实现。从 [0.6.0](release-0.6.md) 升级时，先停掉旧服务，备份完整工作区，再替换程序和服务单元。

[核心与组合包](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.0) · [桌面独立发行](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases) · [Cargo 核心](https://crates.io/crates/mcbtodo/0.7.0) · [Rust SDK](https://crates.io/crates/mcbtodo-client/0.7.0) · [Arch Linux](../distro/aur/README.md) · [Nix 配方](../distro/nix/README.md)

## 选择安装件

Linux、macOS 和 Windows 均提供 64 位 Intel/AMD（`x86_64`）和 ARM（`aarch64`）版本。Linux 组合包包含工作区服务、按需执行的 Worker 和独立桌面。

**下载前先核对仓库。** 核心仓库原始 `v0.7.0` 标签在拆分前发布，那次的核心源码包也带有桌面源码，桌面源码包附 SDK 源码。拆分后的 [mcbtodo-desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 有自己的标签、发行文件和锁文件，直接使用 crates.io 上的 `mcbtodo-client = "=0.7.0"`。同名文件可能来自不同提交，请分别按所属仓库的发布记录验证。

| 需要 | 发行文件 | 文件归属 |
| --- | --- | --- |
| 终端、后台服务、自动化 | `mcbtodo-linux-<arch>.tar.gz` | `usr/bin/mcbtodo`、用户服务单元和许可文件 |
| 只更新独立 GUI | `mcbtodo-desktop-linux-<arch>.tar.gz` | `usr/bin/mcbtodo-desktop`、桌面入口、许可证、说明和 `requires.json`。核心和服务单元由核心安装件管理 |
| 一次安装桌面和核心 | `mcbtodo-suite-linux-<arch>.tar.gz`、DEB、RPM 或 Arch 包 | 组合包管理两份程序、桌面入口和用户服务。避免与拆分包覆盖安装 |
| macOS 离线终端 | `mcbtodo-cli-macos-<arch>.tar.gz` | `mcbtodo`、示例 Markdown 库和说明 |
| Windows 离线终端 | `mcbtodo-cli-windows-<arch>.zip` | `mcbtodo.exe`、示例 Markdown 库和说明 |
| 自行编译 GUI | `mcbtodo-desktop-0.7.0-source.tar.gz` | 桌面仓库的源码、Cargo.lock 和独立 CI，按锁文件从 crates.io 解析 SDK |
| 开发 Rust 应用 | `mcbtodo-client-0.7.0.tar.gz` | 自带一个可构建的消费程序和六个归一化 Rust 包。默认 SDK 通过服务访问数据 |
| 从核心源码构建 | `mcbtodo-0.7.0-source.tar.gz` | 拆分后的源码包仅含核心工作区、SDK、打包工具和相关构建输入。完整测试夹具在仓库中 |

**从 0.6.0 切换时请更新启动命令和下载脚本。** 桌面程序从 `mcbtodo-gui` 改名为 `mcbtodo-desktop`，不提供旧命令别名。`mcbtodo-desktop-linux-<arch>.tar.gz` 从本版起只含桌面端。需要同时安装核心时请改用 `mcbtodo-suite-linux-<arch>.tar.gz`。

把对应的 `.sha256` 放在每份下载件旁边。原始 `v0.7.0` 下载件使用该次发行的 `provenance-linux-<arch>.json` 和 `compatibility-linux-<arch>.json`。拆分后，核心与 SDK 共用 `provenance-linux-<arch>.json`，桌面使用 `provenance-desktop-linux-<arch>.json`。组合包的 `provenance-suite-linux-<arch>.json` 记录两份输入清单。分别核对来源仓库、提交、版本标签、平台、构建配置、SDK、协议和摘要。校验和能发现损坏或拿错文件，仍需从可信渠道核实发行来源。

### macOS 与 Windows

按包内 README 在解压目录中运行。macOS 可用 `./mcbtodo --vault example --timezone Asia/Shanghai outline`，Windows PowerShell 可用 `.\mcbtodo.exe --vault example --timezone Asia/Shanghai outline`。这两套离线包都不含 Linux 服务、Worker 或桌面。Windows 不提供 SQLite 工作区、备份、恢复和私有提案。

### 在独立目录试用

在 Linux 桌面会话中选择下列一种方式，使用新的临时 HOME。首次建库需要在界面确认。试用期间请保留临时目录，已有安装的用户可先检查[服务单元是否冲突](../deploy/systemd/README.md#从旧版或其他渠道迁移)。

**组合包**。从下载目录运行以下命令。

```sh
suite="mcbtodo-suite-linux-$(uname -m)"
sha256sum -c "$suite.tar.gz.sha256" || exit 1
trial=$(mktemp -d "$HOME/mcbtodo-trial.XXXXXXXX") || exit 1
mkdir "$trial/home" || exit 1
tar -xf "$suite.tar.gz" -C "$trial" || exit 1
bin="$trial/$suite/usr/bin"
"$bin/mcbtodo" --version
"$bin/mcbtodo-desktop" --version
env -u MCB_SESSION -u MCB_VAULT HOME="$trial/home" XDG_CONFIG_HOME="$trial/home/.config" \
    MCB_RUNTIME_DIR="$bin" "$bin/mcbtodo-desktop" --setup
```

**分开安装**。按桌面包的 `requires.json` 选择匹配的 Linux 核心，确认两份归档架构一致。仅需终端时可直接[试用核心](../distro/README.md#按平台安装)。

```sh
arch=$(uname -m)
core="mcbtodo-linux-$arch.tar.gz"
gui="mcbtodo-desktop-linux-$arch.tar.gz"
sha256sum -c "$core.sha256" "$gui.sha256" || exit 1
trial=$(mktemp -d "$HOME/mcbtodo-trial.XXXXXXXX") || exit 1
mkdir "$trial/core" "$trial/gui" "$trial/home" || exit 1
tar -xf "$core" -C "$trial/core" || exit 1
tar -xf "$gui" -C "$trial/gui" || exit 1
"$trial/core/usr/bin/mcbtodo" --version
"$trial/gui/usr/bin/mcbtodo-desktop" --version
env -u MCB_SESSION -u MCB_VAULT HOME="$trial/home" XDG_CONFIG_HOME="$trial/home/.config" \
    MCB_RUNTIME_DIR="$trial/core/usr/bin" "$trial/gui/usr/bin/mcbtodo-desktop" --setup
```

两行版本输出应分别为 `mcbtodo 0.7.0` 和 `mcbtodo-desktop 0.7.0`。桌面菜单使用系统安装的绝对路径，手动解压时请直接运行二进制文件。已有当前版本的服务时 GUI 可以单独连接。首次建库、维护或按需启动服务时需要可用的核心。独立 GUI 的升级或卸载只切换其自身目录。不要在全局可写的目录树下部署需要受信任安装路径的 Codex 工作流。

系统包通过原包管理器安装，先检查架构、动态库依赖和签名。桌面需要图形环境、Vulkan 和字体。glibc 版本要求取决于实际构建环境，请检查本次安装包声明的依赖。Nix 目前提供核心包，隔离工作流需要由 root 拥有的多用户 Nix store 和普通用户可用的用户命名空间。先按 [Nix 说明](../distro/nix/README.md)在目标系统复测。详见[发行格式](../distro/README.md)。

### Cargo 和 SDK

在 Linux 执行 `cargo install --locked --version '=0.7.0' mcbtodo` 只安装核心程序。原来的 Daemon、Worker 包已改为库。独立桌面和 SDK 示例分别在各自源码包的顶层运行 `cargo build --locked`。第三方依赖需要网络或已填充的 Cargo 缓存。

SDK 以库的形式随消费程序编译。0.7.0 已删除通用的 `exchange`、`workflow`、`fetch_views` 和 `fetch_views_cancellable`，在线 Markdown 操作使用 `daemon_client::markdown` 和 `runtime`，本地操作使用 `LocalMarkdown`。升级要同时保留旧应用、依赖清单和锁文件。在 Cargo 清单中声明 `mcbtodo-client = "=0.7.0"`，或按 [SDK 接入说明](client-sdk.md) 使用独立归档中的相对路径。先在隔离工作区执行一次读取、提交和回执核对，再切换应用。可选 `markdown-local` 会额外引入应用层和存储依赖。桌面使用 [SDK 的桌面特性](https://github.com/MCB-SMART-BOY/mcbtodo-desktop)，默认 SDK 保持最小依赖。

## 切换前检查脚本和配置

- 快照和历史的公开会话记录不再包含 `verifier` 字段。读取 Markdown 大纲时，工作项必须有 `source` 和 `readiness`，不能用缩进深度猜测文档类型。
- 使用平铺 `[keys]` 的用户先另存配置，按[键位设置](settings.md#从单键表换到模态表)将键绑定改为 `[keys.normal]` 或 `[keys.select]`。无效配置会提示并使用默认键位。
- 旧 Markdown 完成日志须在停写和备份后[离线转换](exchange.md#离线升级-markdown-完成日志)。预览成功后再用 `--apply`。单根 SQLite 的升级步骤不受影响。

## 版本检查与切换

| 检查 | 0.7.0 的要求 | 不满足时 |
| --- | --- | --- |
| Rust API | GUI 精确依赖 SDK 0.7.0，保留对应锁文件 | 拒绝错误版本，重建匹配组合 |
| 客户端与服务 | CLI、GUI、SDK 使用共享 IPC v3。0.6.0 使用 v2 | 双向拒绝写入。旧版可能只显示 IPC JSON 解码错误，先检查仍在运行的服务 |
| 服务与 Worker | 私有协议 v2，同一程序镜像，独立进程 | 核实程序路径、尝试身份和执行授权。替换磁盘文件后重启服务 |
| 工作区 | 保持本次重构前的持久化格式、根身份和提交回执 | 遇到不支持的格式或损坏先停写，按[迁移手册](migration.md)处理，禁止重新建库覆盖 |

1. 盘点安装来源、两端程序、有效用户单元、覆盖项、工作区根、当前进度、会话和未完成工作流。记录 `mcbtodo workspace head`、代表性 `workspace receipt 请求ID` 和 `next --ids`。暂停新操作，核对结果不明的外部执行，退出客户端并停服。
2. 保留旧安装包、配置和服务单元。按[恢复说明](migration.md)备份并验证。若保留原样副本，应停写后完整保留数据、WAL、附件和工作流状态。恢复到新根可能改变世代并撤销凭据，需要重新授权。
3. 用同一包管理器或全新版本目录切换。将脚本中的 `mcb` 改为 `mcbtodo`，将 `mcbtodo-daemon` 改为 `mcbtodo serve`，将旧安装命令改为 `mcbtodo service install`，MCP 使用 `mcbtodo mcp serve`。Worker 只由核心启动。旧短名或辅助程序只清理确定归属的文件。
4. 服务名仍为 `mcbtodo-daemon.service`。按[用户服务迁移指南](../deploy/systemd/README.md)检查 mask、drop-in 和用户单元是否遮蔽系统单元。尊重原有启用策略。需要时执行 `systemctl --user daemon-reload`，再按原策略启动。核对有效 `ExecStart`、`MainPID` 和实际进程路径。
5. 在真实工作区先只读核对根、世代、进度和回执。在隔离工作区运行 [SDK 示例](client-sdk.md) 验证服务可用，完成前置任务并核对后继任务已就绪。一次成功的 `today` 可能走本地路径，无法单独证明服务已切换。

### 回退仅限未写入的切换

停写并核对切换前后完整的工作区进度。确认没有新增写入时，保留切换后的目录，成套恢复切换前的程序、配置、服务单元和独立数据快照。旧程序只打开自己的快照。

**出现新提交或无法证明没有变化时，停止降级。** 保留最新库和回执，用当前版本检查停写后的完整副本与重启后的 `workspace head`、`workspace receipt 请求ID` 和 `next --ids`，必要时向前修复。禁止向旧程序交付新版数据、用旧备份覆盖新写入或重放结果不明的外部效果。

## 复验入口

开发时用 `cargo xtask release-check --sandbox --out-dir target/rehearsal` 验证核心归档。`cargo xtask smoke` 可通过 `--bin-dir` 演练已有程序。正式核心打包不接受外部程序目录。打标签前可在干净提交上执行 `cargo xtask linux-dist --check` 或 `cargo xtask portable-dist --check`，验证本平台的构建与运行流程，演练结束即丢弃临时产物。

以下步骤适用于拆分后的 Linux 发行流程。复现原始 0.7.0 时请使用[该标签的工具](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.7.0/xtask)。核心和桌面分别在与各自版本号一致的已审核标签上打包，工作树和暂存区干净，目标目录尚不存在。先在完整核心检出中验证 Cargo 包和来源。`linux-dist` 构建核心，运行沙箱和解包后的 SDK 消费程序。

```sh
cargo xtask quick
cargo xtask verify
cargo xtask ci
cargo xtask publish-plan
cargo package --workspace --locked --exclude mcbtodo-xtask
cargo xtask verify-crate-packages
cargo xtask source-archive --out-dir target/source
cargo xtask linux-dist --out-dir target/dist
(cd target/source && sha256sum -c ./*.sha256)
(cd target/dist && sha256sum -c ./*.sha256)
```

[组合包工作流](../.github/workflows/suite.yml)使用两份已发布的归档。要在本机验证，可在桌面仓库执行 `scripts/package.sh /tmp/desktop-dist`，或从可信的[桌面发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)下载本机架构的桌面包、来源清单和各自的 `.sha256` 到该目录。回到核心仓库，用 `suite-dist` 核验并组合两个仓库的发行件，再演练实际窗口。

```sh
cargo xtask suite-dist --core-dir target/dist --desktop-dir /tmp/desktop-dist --out-dir target/suite
(cd target/suite && sha256sum -c ./*.sha256)
```

下面的 `OLD` 指向已验证的 0.6.0 组合归档解包后的 `usr` 目录。两个版本须匹配本机架构。基准使用 Xvfb、xdotool、ImageMagick、图形驱动、readelf、fincore、Bash 和 Bubblewrap，冷启动目录需支持磁盘文件页面清退。

```sh
arch=$(uname -m)
trial=$(mktemp -d "$HOME/mcbtodo-bench.XXXXXXXX") || exit 1
tar -xzf "target/suite/mcbtodo-suite-linux-$arch.tar.gz" -C "$trial" || exit 1
BIN="$trial/mcbtodo-suite-linux-$arch/usr/bin"
cargo xtask smoke gui --bin-dir "$BIN" --gui-binary "$BIN/mcbtodo-desktop"
cargo xtask upgrade-rehearsal --old-bin-dir "$OLD/bin" \
    --old-unit "$OLD/lib/systemd/user/mcbtodo-daemon.service" \
    --archive "target/dist/mcbtodo-linux-$arch.tar.gz"
cargo xtask bench release-comparison --legacy "$OLD/bin" --current "$BIN" \
    --cold-dir target --samples 20
cargo xtask desktop-comparison --legacy "$OLD/bin" --current "$BIN" --samples 20
```

复验原生包时请使用对应平台。macOS 和 Windows 分别在 x86_64 与 ARM64 主机上运行 `cargo xtask portable-dist --out-dir target/dist`，只提供离线终端。AUR 固定校验和前需取得两仓的发行源码、两种 Linux 架构的 `mcbtodo-suite` 组合包，以及核心、桌面和组合包各自的来源清单与每份文件的校验和。见[发行流程](../.agents/workflows/release.md)。
