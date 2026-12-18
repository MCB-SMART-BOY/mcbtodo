# Arch Linux 的 mcbtodo 包

[AUR 条目](https://aur.archlinux.org/packages/mcbtodo)使用相同版本 GitHub Release 附带的源码包。安装前核对 `/usr/bin/mcb` 是否由其他包占用，审阅 [PKGBUILD](PKGBUILD) 和 [.SRCINFO](.SRCINFO)。安装后运行 `mcb help today`，再[启动用户服务](../../deploy/systemd/README.md)。安装不会自动启用服务。

| 路径 | 内容 |
| --- | --- |
| `/usr/bin/` | `mcb`、`mcbtodo`、`mcbtodo-daemon`、`mcbtodo-worker` |
| `/usr/lib/systemd/user/` | `mcbtodo-daemon.service` |
| `/usr/share/licenses/mcbtodo/` | 标签归档中的 Apache-2.0 许可 |

## Local checks

从仓库根目录运行。静态检查需要 Arch 的 `makepkg`，只核对脚本语法与元数据。完整构建还需要 Cargo 和可获取的发布源码。

```sh
distro/aur/check.sh --static
distro/aur/check.sh --build
```

更新时先核对[发布记录](../README.md#release-status)，再修改 `pkgver` 和对应 `mcbtodo-<version>-source.tar.gz` 的 SHA-256。在本目录运行 `makepkg --printsrcinfo > .SRCINFO`，回到仓库根目录复查。核对同名包、安装路径、SPDX 标识和许可文件，再使用 `namcap` 检查实际产物。Arch 的 `pkgctl license check` 使用 Arch Linux Contributors 的 0BSD 模板，仓库配方和辅助文件沿用项目 Apache-2.0。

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
