# 在 Linux 上启动和切换 mcbtodo

**首次使用。** [AUR 0.3.1](../../distro/aur/README.md#v031) 安装后从菜单打开 mcbtodo，核对目录再确认创建 SQLite 工作区。默认桌面启动需要 systemd 用户会话。Linux 归档和 Cargo 发行版提供终端程序，首次建库用 `mcb workspace init 我的工作`，已有库跳过这一步。同一账户一次运行一个后台服务。CLI、Daemon、Worker 和可选 GUI 应来自同一次构建，放在同一目录。

**开发树的工作台。** `mcb tui` 和桌面先连接现有服务。没有监听器时，本机所有者可以按以下两种方式启动。0.3.1 的 TUI 要先启动服务，尚无随界面退出的临时服务。

| 启动方式 | 生命周期 |
| --- | --- |
| 常驻 | 匹配的系统安装可按需拉起随包 systemd 用户服务。也可以在另一个终端前台运行 `mcbtodo-daemon`。关闭工作台后服务仍在，适合多个客户端共用 |
| 临时 | 找不到适用的随包单元、路径被用户单元覆盖或从其他目录运行程序时，工作台尝试启动同目录的 Daemon。启动它的客户端退出后服务结束，其他窗口可能需要重连 |

开发树在发现随包服务被明确屏蔽时会报告错误。遇到其他根占用、身份或授权失败时不会接管现有服务。桌面断线后可按 `F5` 重新核对，未确认的写入先查结果。

开发树的用户单元在空账户登录时不建库。找不到已选目录、格式需要升级或建库中断时，服务以状态 78 退出，等待你处理。先运行 `mcb doctor`，找回挂载目录或选择正确的根。其他启动失败每分钟最多尝试五次。若触发启动限制，解决原因后再运行 `systemctl --user reset-failed mcbtodo-daemon.service` 并重新打开工作台。

## 通过 Cargo 安装到当前用户

按[安装指南](../../distro/README.md#cratesio)安装。需要 systemd 托管时，检查路径并生成用户单元。

```sh
command -v mcb mcbtodo mcbtodo-daemon mcbtodo-worker
mcbtodo-daemon install-service
```

服务单元通常位于 `~/.config/systemd/user/mcbtodo-daemon.service`。设置了绝对路径 `XDG_CONFIG_HOME` 时则位于其下的 `systemd/user/`。`ExecStart` 指向当前 Daemon。开发树重复安装相同单元会复用原文件，遇到不同内容或屏蔽设置则保留并提示检查。此命令不会启动服务。

## 从发行包安装到系统目录

AUR 随包安装用户服务，无需再运行 `install-service`。Linux 归档的单元也指向 `/usr/bin/mcbtodo-daemon`。若只解压到了本地目录，可直接运行解压后的服务，或从该目录调用 `./mcbtodo-daemon install-service` 安装对应用户单元。换渠道后检查终端路径和生效的服务。

```sh
type -a mcb mcbtodo mcbtodo-daemon mcbtodo-worker
readlink -f "$(command -v mcbtodo)"
systemctl --user show mcbtodo-daemon.service -p FragmentPath -p ExecStart -p MainPID
systemctl --user cat mcbtodo-daemon.service
```

### 从 Cargo 切换到 AUR

如果桌面反复回到连接页，或 0.3.1 报 `IPC I/O error: No such file or directory`，先查服务。旧版可以占着同一个通信地址，却没有提供 SQLite 工作区所需的凭据。无需重建库、删除锁文件或手工创建 `.owner`。

1. 确认 `/usr/lib/systemd/user/mcbtodo-daemon.service` 存在。若 `FragmentPath` 指向用户目录，检查是否有自定义工作区、参数或环境变量。保留仍需要的设置。
2. 结束正在进行的计时和工作流。运行 `systemctl --user stop mcbtodo-daemon.service`，将整个数据目录（含 WAL）和旧单元另存到私有目录。只在确认旧单元仅改变了程序路径时，将它移出用户单元目录。如果终端还优先命中旧的 Cargo 程序，将对应的旧程序单独备存并移出搜索路径，重新打开终端。
3. 运行 `systemctl --user daemon-reload`，再核对 `FragmentPath` 指向随包单元，`ExecStart` 指向 `/usr/bin/mcbtodo-daemon`。从菜单打开 mcbtodo 或运行 `systemctl --user start mcbtodo-daemon.service`。确认用户服务运行后，用 `mcb workspace status` 核对工作区。单次查询也能离线执行。

## 登录时自动启动

先建库、确认服务路径并退出临时或手动启动的服务。希望登录后自动启动时，以日常登录用户执行。

```sh
systemctl --user daemon-reload
systemctl --user enable --now mcbtodo-daemon.service
mcb workspace status
mcb today
```

运行 `mcb tui` 打开工作台。单独的 Markdown 工作区按[原有日常路径](../../docs/daily-loop.md)初始化，用 `mcb timer status --json` 和 `mcb calendar --daemon --json` 核对。重启服务前先核对运行中的计时和工作流。

## 切换工作区或升级

先退出原库的客户端，结束前台服务。若运行的是 systemd 单元，用 `systemctl --user stop mcbtodo-daemon.service` 停止。升级前按[升级说明](../../docs/release-0.3.md)保留完整原库。开发树用 `mcbtodo-gui --choose` 选择根或备份目录，也可用 `mcb --vault PATH workspace use` 选定已有根。遇到可升级的旧格式，先在新目录生成副本并核对，禁止两份库并行写入。详见[迁移与恢复](../../docs/migration.md)。

修改单元后先执行 `systemctl --user daemon-reload`。重新打开工作台，或用 `systemctl --user start mcbtodo-daemon.service` 恢复常驻。Markdown 工作流的 Worker 槽位变动在服务重启后生效，默认 1 个，范围 1–4。重启时已启动但无法确认的工作需要[核对执行结果](../../docs/workflows.md)。

要停用登录自启并停止服务，运行 `systemctl --user disable --now mcbtodo-daemon.service`。只需暂时停服时用 `systemctl --user stop mcbtodo-daemon.service`。

## 服务连不上或没有提醒

开发树的 `mcb doctor --json` 只读检查所选 SQLite 根的清单、文件元数据、CLI 版本和程序路径。在 Linux 上还检查用户单元、监听器和工作区持有者，不向服务发送请求。`offline` 表示没有套接字。若提示其他根、缺少凭据或无法确认，请检查服务来源后再继续。0.3.1 的 `doctor` 主要用于 Markdown，排查 SQLite 请用上方路径检查和下列服务日志。

```sh
systemctl --user status mcbtodo-daemon.service
journalctl --user-unit mcbtodo-daemon.service -b -n 50
mcb doctor --json
```

| 现象 | 排查 |
| --- | --- |
| `Failed to connect to bus` | 在目标用户已登录的会话运行。没有用户管理器时用前台服务 |
| `203/EXEC` | 查 `ExecStart`、文件执行权限和架构，确认 CLI 与服务版本一致 |
| 状态目录权限错误 | `~/.mcbtodo/state` 应由本人持有，权限 `0700`。先核对启动用户和工作区位置 |
| 已有进程持锁 | 找到手动启动的 Daemon 并正常停止，再启动用户服务。保留锁文件 |
| 有提醒记录却没收到桌面通知 | `mcb notifications --reminders` 查记录。`notification_desktop` 的 `skipped` 表示缺少会话总线，`warning` 可能表示找不到 `notify-send`。以服务进程环境为准 |

开发者可在[构建发行程序](../../CONTRIBUTING.md)后运行 `cargo xtask smoke-systemd`。它用 Bubblewrap 和临时用户服务检查计时跨窗口延续、日历写入、重启和视图恢复，临时服务禁用桌面通知。
