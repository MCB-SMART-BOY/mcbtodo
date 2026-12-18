# 在 Linux 登录时启动 mcbtodo

前提是当前用户能访问 systemd 用户管理器。只想在终端临时使用时，直接运行 [`mcbtodo-daemon`](../../README.md#开始使用)。两种启动方式共用默认工作区，一次只启动一个 Daemon。

## 通过 Cargo 安装到当前用户

按[安装指南](../../distro/README.md#cratesio)安装 CLI、Daemon 和 Worker。确认它们在同一个固定目录，再创建用户服务。

```sh
command -v mcb mcbtodo mcbtodo-daemon mcbtodo-worker
mcbtodo-daemon install-service
```

服务单元通常位于 `~/.config/systemd/user/mcbtodo-daemon.service`。设置了绝对路径 `XDG_CONFIG_HOME` 时则位于其下的 `systemd/user/`。`ExecStart` 指向当前 Daemon。已有用户单元会保留。移动程序或更换安装渠道后用 `systemctl --user edit --full mcbtodo-daemon.service` 更新路径。

## 从发行包安装到系统目录

AUR 会安装用户单元。Linux 归档将单元放在 `usr/lib/systemd/user/`，程序放在 `usr/bin/`。使用系统单元时，下面的命令应显示 `/usr/bin/mcbtodo-daemon`。以前安装的用户级文件可能优先于系统单元。

```sh
systemctl --user cat mcbtodo-daemon.service
```

## 启动和使用

以日常登录用户执行。已有库升级请先按[升级步骤](../../docs/release-0.2.md)停服、备份和核对版本。

```sh
mcb init
systemctl --user daemon-reload
systemctl --user enable --now mcbtodo-daemon.service
mcb timer status --json
mcb calendar --daemon --json
```

后两条应收到服务返回的结果。运行 `mcb tui` 打开工作台，按 `q` 关闭界面，计时仍会继续。重新进入 TUI 后用 `:timer status` 核对。服务随用户管理器运行。重启服务前先核对运行中的计时和工作流。

## 什么时候重启

更新程序或在设置中调整 Worker 槽位后执行 `systemctl --user restart mcbtodo-daemon.service`。修改单元文件后先运行 `systemctl --user daemon-reload`。服务默认 1 个槽，范围 1–4，启动参数优先。重启时已启动但无法确认的工作需要[核对执行结果](../../docs/workflows.md)。

要停用登录自启并停止服务，运行 `systemctl --user disable --now mcbtodo-daemon.service`。只需暂时停服时用 `systemctl --user stop mcbtodo-daemon.service`。

## 服务连不上或没有提醒

```sh
systemctl --user status mcbtodo-daemon.service
journalctl --user-unit mcbtodo-daemon.service -b -n 50
mcb doctor --json
```

| 现象 | 排查 |
| --- | --- |
| `Failed to connect to bus` | 在目标用户已登录的会话运行。没有用户管理器时用前台服务 |
| `203/EXEC` | 查 `ExecStart`、文件执行权限和架构，确认 CLI 与服务版本一致 |
| 状态目录缺失或权限错误 | 用服务用户运行 `mcb init`。`~/.mcbtodo/state` 应由本人持有，权限 `0700` |
| 已有进程持锁 | 找到手动启动的 Daemon 并正常停止，再启动用户服务。保留锁文件 |
| 有提醒记录却没收到桌面通知 | `mcb notifications --reminders` 查记录。`notification_desktop` 的 `skipped` 表示缺少会话总线，`warning` 可能表示找不到 `notify-send`。以服务进程环境为准 |

开发者可在[构建发行程序](../../CONTRIBUTING.md)后运行 `cargo xtask smoke-systemd`。它用 Bubblewrap 和临时用户服务检查计时跨窗口延续、日历写入、重启和视图恢复，临时服务禁用桌面通知。
