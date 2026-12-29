# Arch Linux 核心包

`mcbtodo` 从锁定的核心源码构建，`mcbtodo-bin` 使用同一版本的预编译归档。二选一，均支持 x86_64 与 aarch64。预编译包还提供带版本的 `mcbtodo` 并与同名源码包互斥。

## 选包并核对版本

| 要使用的包 | 取配方 | 当前配方和上一版快照 |
| --- | --- | --- |
| 从源码构建 `mcbtodo` | [AUR 源码包](https://aur.archlinux.org/packages/mcbtodo) | [核心主线的源码配方](https://github.com/MCB-SMART-BOY/mcbtodo/tree/main/distro/aur) · [0.12.0-1 的 .SRCINFO](https://github.com/MCB-SMART-BOY/mcbtodo/blob/801b8fc10cdd96147264f6a7db9d744c41317f47/distro/aur/.SRCINFO) |
| 安装发行二进制 `mcbtodo-bin` | [AUR 预编译包](https://aur.archlinux.org/packages/mcbtodo-bin) | [核心主线的预编译配方](https://github.com/MCB-SMART-BOY/mcbtodo/tree/main/distro/aur-bin) · [0.12.0-1 的 .SRCINFO](https://github.com/MCB-SMART-BOY/mcbtodo/blob/801b8fc10cdd96147264f6a7db9d744c41317f47/distro/aur-bin/.SRCINFO) |

从完整的核心仓库 Git 检出根目录查看两份配方。若已单独从 AUR 获取配方，可在该目录只检查它的 `.SRCINFO` 和 `PKGBUILD`。

```sh
grep -E '^[[:space:]]*(pkgver|pkgrel|provides|conflicts) =' distro/aur/.SRCINFO distro/aur-bin/.SRCINFO
```

核对 0.12.3-1 时，两份配方都应有 `pkgver = 0.12.3`、`pkgrel = 1`，并提供下面的完整 IPC 能力。若版本或协议有差异，请先核对配方出处，别靠改版本号强行配对。发行用的构建源码包没有这两份 `.SRCINFO`，不能在解包目录做配方维护。

**核对配方版本。** [核心 0.12.3](../../docs/release-0.12.3.md) 对应 `mcbtodo-workspace-ipc-13-segments-v2.plan-set-v2.vault-v1.errors-v1`。安装前请核对实际配方的 `.SRCINFO` 中的 `pkgver` 和 `provides`。

`v0.12.3` 标签里的 `distro/aur` 与 `distro/aur-bin` 各有两类文件。

- `PKGBUILD` 与 `.SRCINFO` 仍固定上一版核心 0.12.2 和 IPC 13。两版的协议相同，单看 IPC 无法分辨核心版本。更早的 `v0.12.0` 标签里则是核心 0.11.0 和 IPC 12。
- `PKGBUILD.in` 是生成模板。核心发行并校验源码和两种架构的归档后，维护者用 [`cargo xtask aur --pin`](#更新发行配方) 填入版本、完整能力名和 SHA-256，另行更新配方。请勿手改旧包的版本或协议标记。

两个包均安装 `/usr/bin/mcbtodo`、`/usr/lib/systemd/user/mcbtodo-daemon.service`、版本记录和许可文件。用户服务执行 `/usr/bin/mcbtodo serve`。核心可单独安装和升级，不拉取图形栈、字体或任何桌面归档。

图形客户端由 [mcbtodo-desktop 仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/distro/aur) 维护。Desktop 0.15.0 和 0.16.0 的预编译包依赖 `mcbtodo-bin` 和完整的 IPC 13 能力，请同时选用两份预编译配方。Desktop 0.13.0 和 0.14.0 也要求 IPC 13，0.12.0 要求 IPC 12，Desktop 0.11.1 至 0.11.4 使用 IPC 9。Desktop 0.10.1 要求 IPC 5，使用该版桌面时请保留核心 0.9.1 和原工作区。若包管理器报告契约冲突，请先核对所需版本。

<a id="从-ipc-5-升级到-ipc-9"></a>

<a id="升级到-ipc-12"></a>

## 升级到 IPC 13

如果本机已安装旧协议的核心和桌面，单独升级其中一个会导致依赖冲突。只安装了核心的用户可以单独升级核心。

1. 在与目标机器架构相同的干净 chroot 或独立构建环境中，按原有包名各选一份核心和桌面配方。核对核心的 `provides` 与桌面的 `depends` 都包含 `mcbtodo-workspace-ipc-13-segments-v2.plan-set-v2.vault-v1.errors-v1`。用普通账户构建核心包，先把它安装到构建环境，再构建桌面包。将两个成品包复制到目标机器。
2. 按[停服与备份步骤](../../docs/migration.md#升级旧-sqlite-工作区)保存旧程序、原工作区和回执。将 `CORE_PKG` 和 `DESKTOP_PKG` 分别设为两个本地包文件的完整路径，用 `sudo pacman -U "$CORE_PKG" "$DESKTOP_PKG"` 在一次事务中升级。出现依赖错误时先核对配方和缺失的依赖，勿用 `--nodeps` 或 `-d` 跳过检查。
3. 运行 `/usr/bin/mcbtodo --build-info` 和 `/usr/bin/mcbtodo-desktop --build-info`，确认两端的 `workspace_ipc` 都是 `13`，`workspace_contract` 都是 `segments-v2.plan-set-v2.vault-v1.errors-v1`。安装软件包不会转换旧库。按[旧库升级与回退](../../docs/release-0.12.md#升级和回退)判断是否需要转换，核对后再启用新服务。

## Local checks

在 Arch Linux 上用普通账户从**完整 Git 检出的仓库根目录**运行。需要 Rust、makepkg、bsdtar 和各配方列出的依赖。请在配方与工具的工作区 IPC 匹配时执行下列检查。更新配方时，先按下节核验并固定发行件。以下命令仅检查和构建包。

```sh
cargo xtask aur
cargo xtask aur --build
```

第一条检查 `PKGBUILD` 与 `.SRCINFO`、下载地址、架构、校验值、依赖和冲突关系。第二条在临时目录用 makepkg 校验并构建两个包，检查本机程序版本和 `serve --help`。默认输出到仓库根目录下的 `target/aur/`（独立于 `CARGO_TARGET_DIR`），可通过 `PKGDEST` 指定。使用 `SRCDEST` 离线缓存时，源码名为 `mcbtodo-<版本>-source.tar.gz`，预编译包缓存名为 `mcbtodo-<版本>-linux-<架构>.tar.gz`。

## 更新发行配方

取回核心版本标签和该标签下的 GitHub Release 文件，保留原始下载名并置于同一目录。需要下列文件及各自的 `.sha256`。架构同时取 `x86_64` 与 `aarch64`。

- `mcbtodo-<版本>-source.tar.gz`
- `mcbtodo-linux-<架构>.tar.gz`
- `provenance-linux-<架构>.json`

```sh
(umask 022 && cargo xtask aur --pin /path/to/core-assets)
cargo xtask aur
```

版本取自工作区核心包。工具使用对应的 Git 标签重建源码 tar，比对完整内容，并从标签锁文件核对发行二进制所使用的 SDK。两种架构都要通过来源清单、摘要、ELF 和服务单元检查。全部通过后才根据 [源码模板](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.3/distro/aur/PKGBUILD.in) 与 [预编译模板](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.3/distro/aur-bin/PKGBUILD.in) 更新各自的 `PKGBUILD` 和 `.SRCINFO`。命令只修改本地配方，不向 AUR 发布。
