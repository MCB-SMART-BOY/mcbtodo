# 在 Linux 上启动和切换 mcbtodo

以下命令适用于[核心 0.11.0](../../docs/release-0.11.md)。服务和客户端使用工作区 IPC 12。配套桌面为 Desktop 0.12.0。仍需 Desktop 0.10.1 时，请保留[核心 0.9.1 和原工作区](../../docs/release-0.9.1.md)。升级时先核对下方的[服务迁移步骤](#从旧版或其他渠道迁移)。

**首次使用。** 运行 `mcbtodo tui` 核对目录并确认创建 SQLite 工作区，或运行 `mcbtodo workspace init 我的工作`。已有库跳过这一步。同一账户一次运行一个后台服务。终端、后台服务和 Worker 都由核心程序 `mcbtodo` 启动。

**跨账号访问。** 标准单元启动 `mcbtodo serve`，默认只开放同一系统账号的本地套接字。要向同机其他账号或其他设备共享 Scope，先停用正在持有该根的服务，再按[服务端与会话配置](../../docs/scope-authorization.md#同机跨账号与跨设备)显式启用 TLS。只供同机使用时绑定回环地址。接收者使用自己的账号和获发的会话文件，管理权交接不改变服务账号。

## 工作台如何连接服务

`mcbtodo tui` 和交互式 Shell 先连接现有服务。本机启动逻辑适用于没有指定具名会话的客户端。具名会话、认证失败、已连接到其他工作区或提交结果未知时，都不会自动启动或接管服务。

| 现场情况 | 启动和退出 |
| --- | --- |
| 已验证的用户单元或随包单元，且工作区匹配 | 请求 systemd 启动。客户端退出后服务继续运行。也可以手动运行 `mcbtodo serve` |
| 没有单元、单元文件匹配但用户管理器离线，或明确选择了另一个工作区 | 尝试 `mcbtodo serve --vault PATH --attached`。启动者退出后关闭控制管道，服务结束，其他客户端可能需要重连 |
| 单元被屏蔽、存在覆盖配置、加载状态与文件不一致、管理器环境冲突或查询失败 | 保留现场并报告问题。处理冲突后再启动，不会绕过配置另起临时进程 |

`service install`、`doctor` 和工作台共用同一套检查。除单元来源、路径与参数外，还检查 drop-in、管理器的 HOME、委派会话、所选根以及运行中的程序和实参。检查时不会自动重载或改写单元。用户管理器离线时只验证文件，`doctor` 将匹配的文件标为 warning。发现自定义配置时，可检查下方列出的属性或自行管理前台服务。

附着模式需要显式根目录和一条专用、阻塞、只读的匿名管道。终端、普通文件或命名管道均不可代替。并发首启时，只有附着子进程因状态锁竞争退出才会返回 75。客户端在原有 8 秒期限内等待，并核对实际接入的工作区和身份。其他启动错误直接报告。断线后先用原会话核对未确认写入的回执。

用户单元在空账户登录时不建库。找不到已选目录、格式需要升级或建库中断时，服务以状态 78 退出，等待你处理。先运行 `mcbtodo doctor`，找回挂载目录或选择正确的根。其他启动失败每分钟最多尝试五次。若触发启动限制，解决原因后再运行 `systemctl --user reset-failed mcbtodo-daemon.service` 并重新打开工作台。

## 通过 Cargo 安装到当前用户

用 `cargo install --locked --version '=0.11.0' mcbtodo` 安装核心。需要 systemd 托管时，检查路径并生成用户单元。

```sh
command -v mcbtodo
mcbtodo service install
```

服务单元通常位于 `~/.config/systemd/user/mcbtodo-daemon.service`。设置了绝对路径 `XDG_CONFIG_HOME` 时则位于其下的 `systemd/user/`。`ExecStart` 使用当前核心的绝对路径，后接独立的 `serve` 参数。重复安装会保留相同文件。管理器离线时会说明实际命令尚未核实。遇到不同内容、屏蔽或覆盖设置则保留并提示检查。安装不会启用或启动服务。

## 从发行包安装到系统目录

系统包的用户单元位于 `/usr/lib/systemd/user/mcbtodo-daemon.service`，启动命令为 `/usr/bin/mcbtodo serve`。随包安装时无需另行生成用户单元。若只把归档解压到了本地目录，可从核心程序所在目录运行 `./mcbtodo serve`，或在确认该目录长期可用后运行 `./mcbtodo service install`。

[Nix 配方](../../distro/nix/README.md)使用本次构建的 store 绝对路径。换代后先核对 `FragmentPath` 和 `ExecStart`。若用户单元还指向旧程序，先备份并检查自定义内容，再切换到新单元。仅更新 profile 无法替换已运行的进程。

## 从旧版或其他渠道迁移

用 `mcbtodo --build-info` 核对 `workspace_ipc` 为 12 且 `workspace_contract` 为 `segments-v2.plan-set-v1.vault-v1`。替换磁盘文件不会切换正在运行的服务。旧客户端连接新服务时可能只能看到 IPC JSON 错误，新客户端连接旧服务会报告协议版本不符。先检查终端和服务分别使用哪份安装，保留请求 ID。无需重建库、删除锁文件或手工创建 `.owner`。单元内容可能含私人配置，仅在本机检查。

```sh
type -a mcbtodo
readlink -f "$(command -v mcbtodo)"
mcbtodo --version
systemctl --user show mcbtodo-daemon.service -p FragmentPath -p DropInPaths -p ExecStart -p MainPID
systemctl --user cat mcbtodo-daemon.service
pid=$(systemctl --user show mcbtodo-daemon.service -p MainPID --value)
if [ "${pid:-0}" -gt 0 ]; then
  readlink "/proc/$pid/exe"
  tr '\0' '\n' < "/proc/$pid/cmdline"
fi
```

1. 结束计时和工作流，确认没有待核对的写入。对 SQLite 工作区，用匹配的旧客户端运行 `mcbtodo workspace head`，记录根、epoch、序号和摘要。退出临时服务所属客户端，停止手动服务或运行 `systemctl --user stop mcbtodo-daemon.service`。将完整工作区（含隐藏目录和 WAL）、配置、单元、覆盖文件及旧安装包另存到私有目录。
2. 切换前检查目标目录中 `mcbtodo` 的归属。旧短命令由原安装渠道管理，保留来源不明的文件。遇到同名文件或悬空链接时先停下核对。用原包管理器升级，手动安装可换到新的固定目录。不要向旧目录直接覆盖解包。核对所有客户端的 IPC 版本。旧库需要转换时，先按[旧工作区转换](../../docs/scope-authorization.md#旧工作区转换)在新目录完成并核对历史、授权与登录状态，再用 `mcbtodo --vault 新根 workspace use` 选定目标根。
3. 用 `mcbtodo doctor --json` 检查 `systemd_unit`。旧用户单元优先于随包单元。若它只指定旧程序路径，将它备份到单元搜索路径以外。系统包使用随包单元，Cargo 或独立目录安装运行 `mcbtodo service install`。有自定义参数、环境变量、屏蔽设置或覆盖文件时逐项保留和复核。路径含空格时仅给程序路径加引号，`serve` 是独立参数。建议让安装命令处理路径转义。
4. 运行 `systemctl --user daemon-reload`，重新核对上方的 `FragmentPath`、`DropInPaths` 和 `ExecStart`。确认路径和参数后执行 `systemctl --user start mcbtodo-daemon.service`，再核对 PID、实际程序和参数。若程序路径末尾出现 `(deleted)`，先停止旧进程。用 `mcbtodo workspace status` 核对 `head`。没有服务时 CLI 也能独占打开工作区，单次查询成功不能证明服务已切换。
5. 确认新服务正常后，用原安装渠道清理归属明确的旧版 `mcbtodo-daemon` 和 `mcbtodo-worker`。保留工作区、个人配置、回执和回退所需的安装包。

### 切换后只向前写入

先停写、停服，保留最新完整工作区和所有请求 ID。未转换格式时，用新版 `workspace head` 与切换前记录逐项比对。转换产生新世代时，以转换核验后的游标为基准。只有确认切换后没有新增写入或未决操作，才可以放弃这次切换。将已升级的目录另存，在独立目录恢复切换前的完整快照和配套旧程序、单元及设置。旧程序只打开原来的快照。

**已有新写入或无法确认进度时，禁止原地降级。** 保留最新数据，用当前版本在离线副本和服务重启后分别核对 `workspace head` 的全部字段、`workspace receipt 请求ID` 返回的完整回执和 `next --ids` 给出的就绪项。需要修复时向前修复，禁止用旧备份覆盖当前工作区。外部执行结果不明时先核实回执，避免重复执行。

维护者可在支持 Bubblewrap 的 Linux 上运行以下演练。使用可信的本机 0.6.0 解包目录和待验核心归档，旁边保留同名 `.sha256` 文件。

```sh
cargo xtask upgrade-rehearsal \
  --old-bin-dir "$old/usr/bin" \
  --old-unit "$old/usr/lib/systemd/user/mcbtodo-daemon.service" \
  --archive "$assets/mcbtodo-linux-$(uname -m).tar.gz"
```

演练使用临时 HOME 和安装目录，用 `systemd-analyze --user verify` 离线解析单元，直接启动服务并核对进程。它测试干净安装、冲突、遮蔽、混版拒绝、零写入时恢复切换前快照、新写入后阻止降级和卸载。它不操作登录会话中的服务管理器，也不覆盖发行版包管理器的安装测试。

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

先退出原库的客户端，结束前台服务。若运行的是 systemd 单元，用 `systemctl --user stop mcbtodo-daemon.service` 停止。升级前按[切换指南](../../docs/release-0.11.md)保留完整原库。用 `mcbtodo --vault PATH workspace use` 选定已有根。遇到可升级的旧格式，先在新目录生成副本并核对，禁止两份库并行写入。详见[迁移与恢复](../../docs/migration.md)。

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
