# 在 Linux 上启动和切换 mcbtodo

以下命令适用于当前开发树。已发布的 [0.6.0 安装包](../../distro/README.md#已发布的-060) 仍提供单独的服务程序和 Worker。升级时先核对下方的[服务迁移步骤](#从旧版或其他渠道迁移)。

**首次使用。** 从菜单打开桌面程序，核对目录再确认创建 SQLite 工作区，或运行 `mcbtodo workspace init 我的工作`。已有库跳过这一步。同一账户一次运行一个后台服务。终端、后台服务和 Worker 都由核心程序 `mcbtodo` 启动。可选的桌面程序 `mcbtodo-gui` 可与核心放在同一目录，分开安装时按[桌面说明](../../desktop/README.md#独立构建与启动)配置 `MCB_RUNTIME_DIR`。

## 工作台如何连接服务

`mcbtodo tui` 和桌面先连接现有服务。没有监听器时，本机所有者打开工作台可以按以下方式启动服务。

| 启动方式 | 生命周期 |
| --- | --- |
| 常驻 | 匹配的系统安装可按需拉起随包 systemd 用户服务。也可以在另一个终端前台运行 `mcbtodo serve`。关闭工作台后服务仍在，适合多个客户端共用 |
| 临时 | 找不到适用的随包单元、路径被用户单元覆盖或从其他目录运行程序时，工作台尝试启动 `mcbtodo serve --vault PATH --attached`。启动它的客户端退出后服务结束，其他客户端可能需要重连 |

仅当随包单元、命令、所选工作区和服务管理器的主目录匹配，且没有额外的覆盖配置时，工作台才会请求 systemd 启动服务。发现随包服务被明确屏蔽时会报告错误。遇到其他根占用、身份或授权失败时不会接管现有服务。桌面断线后可按 `F5` 重新核对，未确认的写入先查结果。

用户单元在空账户登录时不建库。找不到已选目录、格式需要升级或建库中断时，服务以状态 78 退出，等待你处理。先运行 `mcbtodo doctor`，找回挂载目录或选择正确的根。其他启动失败每分钟最多尝试五次。若触发启动限制，解决原因后再运行 `systemctl --user reset-failed mcbtodo-daemon.service` 并重新打开工作台。

## 通过 Cargo 安装到当前用户

按[开发树安装指南](../../distro/README.md#当前开发树)安装。新版使用 `mcbtodo service install` 替代旧版 `mcbtodo-daemon install-service`。需要 systemd 托管时，检查路径并生成用户单元。

```sh
command -v mcbtodo
mcbtodo service install
```

服务单元通常位于 `~/.config/systemd/user/mcbtodo-daemon.service`。设置了绝对路径 `XDG_CONFIG_HOME` 时则位于其下的 `systemd/user/`。`ExecStart` 使用当前核心的绝对路径，后接独立的 `serve` 参数。重复安装相同单元会复用原文件，遇到不同内容或屏蔽设置则保留并提示检查。安装不会启用或启动服务。

## 从发行包安装到系统目录

系统包的用户单元位于 `/usr/lib/systemd/user/mcbtodo-daemon.service`，启动命令为 `/usr/bin/mcbtodo serve`。随包安装时无需另行生成用户单元。若只把归档解压到了本地目录，可从核心程序所在目录运行 `./mcbtodo serve`，或在确认该目录长期可用后运行 `./mcbtodo service install`。

## 从旧版或其他渠道迁移

旧版服务可能占着同一个通信地址，却没有提供 SQLite 工作区所需的凭据。无需重建库、删除锁文件或手工创建 `.owner`。先检查终端和服务分别使用哪份安装。

```sh
type -a mcbtodo
readlink -f "$(command -v mcbtodo)"
systemctl --user show mcbtodo-daemon.service -p FragmentPath -p DropInPaths -p ExecStart -p MainPID
systemctl --user cat mcbtodo-daemon.service
```

1. 结束正在进行的计时和工作流，退出临时服务所属客户端，停止手动服务或运行 `systemctl --user stop mcbtodo-daemon.service`。将整个数据目录（含 WAL）、旧单元和自定义设置另存到私有目录。
2. 切换到新核心。若旧用户单元仅指定了旧版程序路径，将它移出用户单元目录。使用系统包时确认随包单元存在，使用 Cargo 安装时运行 `mcbtodo service install`。若有自定义参数、环境变量、屏蔽设置或覆盖文件，逐项核对后决定如何保留。将旧命令 `mcbtodo-daemon` 改为 `mcbtodo serve`，保留仍需的参数。
3. 运行 `systemctl --user daemon-reload`，重新核对上方输出中的 `FragmentPath` 和 `ExecStart`。确认路径正确且有 `serve` 参数后运行 `systemctl --user start mcbtodo-daemon.service`，用 `mcbtodo workspace status` 核对工作区。
4. 确认新服务正常后，再清理能确认归属的旧程序。若需要回退，先停服，再配套恢复旧版程序和旧单元，重新加载并核对路径。

### 从 Cargo 切换到 AUR

按上面的迁移步骤核对用户单元是否覆盖随包单元。切换后，`FragmentPath` 应指向 `/usr/lib/systemd/user/mcbtodo-daemon.service`。如果终端仍优先找到旧的 Cargo 安装，检查 `type -a mcbtodo`，确认程序归属后再调整搜索路径。使用已发布版本时，请按[对应版本的 AUR 说明](../../distro/aur/README.md)核对服务命令。

## 登录时自动启动

先建库、确认服务路径并退出临时或手动启动的服务。希望登录后自动启动时，以日常登录用户执行。

```sh
systemctl --user daemon-reload
systemctl --user enable --now mcbtodo-daemon.service
mcbtodo workspace status
mcbtodo today
```

运行 `mcbtodo tui` 打开工作台。单独的 Markdown 工作区按[原有日常路径](../../docs/daily-loop.md)初始化，用 `mcbtodo timer status --json` 和 `mcbtodo calendar --daemon --json` 核对。重启服务前先核对运行中的计时和工作流。

## 切换工作区或升级

先退出原库的客户端，结束前台服务。若运行的是 systemd 单元，用 `systemctl --user stop mcbtodo-daemon.service` 停止。升级前按[升级说明](../../docs/release-0.3.md)保留完整原库。用 `mcbtodo-gui --choose` 选择根或备份目录，也可用 `mcbtodo --vault PATH workspace use` 选定已有根。遇到可升级的旧格式，先在新目录生成副本并核对，禁止两份库并行写入。详见[迁移与恢复](../../docs/migration.md)。

修改单元后先执行 `systemctl --user daemon-reload`。重新打开工作台，或用 `systemctl --user start mcbtodo-daemon.service` 恢复常驻。Markdown 工作流的 Worker 槽位变动在服务重启后生效，默认 1 个，范围 1–4。重启时已启动但无法确认的工作需要[核对执行结果](../../docs/workflows.md)。

要停用登录自启并停止服务，运行 `systemctl --user disable --now mcbtodo-daemon.service`。只需暂时停服时用 `systemctl --user stop mcbtodo-daemon.service`。

## 服务连不上或没有提醒

`mcbtodo doctor --json` 只读检查所选 SQLite 根的清单、文件元数据、CLI 版本和程序路径。在 Linux 上还检查用户单元、监听器和工作区持有者，不向服务发送请求。`offline` 表示没有套接字。若提示单元与当前安装不同、其他根占用、缺少凭据或无法确认，请先核对生效的服务和日志。

```sh
systemctl --user status mcbtodo-daemon.service
journalctl --user-unit mcbtodo-daemon.service -b -n 50
mcbtodo doctor --json
```

| 现象 | 排查 |
| --- | --- |
| `Failed to connect to bus` | 在目标用户已登录的会话运行。没有用户管理器时用前台服务 |
| `203/EXEC` | 查 `ExecStart`、文件执行权限和架构，确认 CLI 与服务版本一致 |
| 状态目录权限错误 | `~/.mcbtodo/state` 应由本人持有，权限 `0700`。先核对启动用户和工作区位置 |
| 已有进程持锁 | 找到手动启动的 Daemon 并正常停止，再启动用户服务。保留锁文件 |
| 有提醒记录却没收到桌面通知 | `mcbtodo notifications --reminders` 查记录。`notification_desktop` 的 `skipped` 表示缺少会话总线，`warning` 可能表示找不到 `notify-send`。以服务进程环境为准 |

开发者可在[构建发行程序](../../CONTRIBUTING.md)后运行 `cargo xtask smoke-systemd`。它用 Bubblewrap 和临时用户服务检查计时跨窗口延续、日历写入、重启和视图恢复，临时服务禁用桌面通知。
