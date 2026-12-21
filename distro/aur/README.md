# Arch Linux 核心包

`mcbtodo` 从锁定的核心源码构建，`mcbtodo-bin` 使用同一版本的预编译归档。二选一，均支持 x86_64 与 aarch64。二者均提供 `mcbtodo-workspace-ipc-5`。预编译包还提供带版本的 `mcbtodo` 并与同名源码包互斥。

两个包均安装 `/usr/bin/mcbtodo`、`/usr/lib/systemd/user/mcbtodo-daemon.service`、版本记录和许可文件。用户服务执行 `/usr/bin/mcbtodo serve`。核心可单独安装和升级，不拉取图形栈、字体或任何桌面归档。

图形客户端由 [mcbtodo-desktop 仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/distro/aur) 维护。先安装提供对应工作区协议的核心，再安装桌面。卸载桌面会保留核心和用户服务。相同协议下可单独升级核心。若要更换协议，请先移除桌面，或在同一次 pacman 事务中升级到匹配的两个包。

## Local checks

使用普通账户在 Arch Linux 运行。需要 Rust、makepkg、bsdtar 和各配方列出的依赖。下列命令只检查和构建包，不安装。

```sh
cargo xtask aur
cargo xtask aur --build
```

第一条检查 `PKGBUILD` 与 `.SRCINFO`、下载地址、架构、校验值、依赖和冲突关系。第二条在临时目录用 makepkg 校验并构建两个包，检查本机程序版本和 `serve --help`。默认输出到 `target/aur/`，可通过 `PKGDEST` 指定。使用 `SRCDEST` 离线缓存时，源码名为 `mcbtodo-<版本>-source.tar.gz`，预编译包缓存名为 `mcbtodo-<版本>-linux-<架构>.tar.gz`。

## 更新发行配方

取回核心版本标签和该标签下的 GitHub Release 文件，保留原始下载名并置于同一目录。需要下列文件及各自的 `.sha256`。架构同时取 `x86_64` 与 `aarch64`。

- `mcbtodo-<版本>-source.tar.gz`
- `mcbtodo-linux-<架构>.tar.gz`
- `provenance-linux-<架构>.json`

```sh
(umask 022 && cargo xtask aur --pin /path/to/core-assets)
cargo xtask aur
```

版本取自工作区核心包。工具使用对应的 Git 标签重建源码 tar，比对完整内容，并从标签锁文件核对发行二进制所使用的 SDK。两种架构都要通过来源清单、摘要、ELF 和服务单元检查。全部通过后才根据 [源码模板](PKGBUILD.in) 与 [预编译模板](../aur-bin/PKGBUILD.in) 更新各自的 `PKGBUILD` 和 `.SRCINFO`。命令只修改本地配方，不向 AUR 发布。
