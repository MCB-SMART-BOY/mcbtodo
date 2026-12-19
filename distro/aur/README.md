# Arch Linux 的 mcbtodo 包

[AUR 条目](https://aur.archlinux.org/packages/mcbtodo)使用相同版本 GitHub Release 附带的源码包。安装前核对 `/usr/bin/mcb` 是否由其他包占用，审阅 [PKGBUILD](PKGBUILD) 和 [.SRCINFO](.SRCINFO)。安装后运行 `mcb help today`，再[启动用户服务](../../deploy/systemd/README.md)。安装不会自动启用服务。0.3.0 的归档没有桌面程序；用下一版带 GUI 的归档打包后，可从应用菜单直接打开。

| 路径 | 内容 |
| --- | --- |
| `/usr/bin/` | `mcb`、`mcbtodo`、`mcbtodo-daemon`、`mcbtodo-worker` |
| `/usr/bin/mcbtodo-gui` | 桌面程序（0.3.0 之后的归档） |
| `/usr/share/applications/mcbtodo.desktop` | 应用菜单入口（0.3.0 之后的归档） |
| `/usr/lib/systemd/user/` | `mcbtodo-daemon.service` |
| `/usr/share/licenses/mcbtodo/` | Apache-2.0 许可，0.3.0 起同时提供第三方声明 |

## Local checks

从仓库根目录运行。静态检查需要 Arch 的 `makepkg`，核对脚本语法、元数据、一致的版本号和下载地址、SHA-256 格式。完整构建还需要 Cargo 和可获取的发布源码，此时 `makepkg` 对下载内容实际计算摘要。

```sh
cargo xtask aur
cargo xtask aur --build
```

可用 `SRCDEST` 指向已核对的自制源码包目录，`PKGDEST` 和 `BUILDDIR` 分别指向检出之外的包输出与临时构建目录。这样可以在公开上传之前用完全相同的源码包演练构建。0.3.0 的配方仍可用，首次带桌面的包请使用新标签与新归档，不能覆盖旧资产。

桌面包验收：在干净的 Arch 环境安装成品，从应用菜单打开 mcbtodo，确认全新用户可点按创建 SQLite 并进入工作台，不需要终端。重开应连到同一个根。再用旧 Markdown 的一次性副本验证保留原库的入口；已有其他根的常驻服务不应被隐式停止。原生 ARM64 Wayland 需要独立验收。

更新时先核对[发布记录](../README.md#release-status)，再修改 `pkgver` 和对应 `mcbtodo-<version>-source.tar.gz` 的 SHA-256。在本目录运行 `makepkg --printsrcinfo > .SRCINFO`，回到仓库根目录复查。核对同名包、安装路径、SPDX 标识和许可文件，再使用 `namcap` 检查实际产物。Arch 的 `pkgctl license check` 使用 Arch Linux Contributors 的 0BSD 模板，仓库配方和辅助文件沿用项目 Apache-2.0。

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
