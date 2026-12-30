# 在 Linux 上启动和切换 mcbtodo

同一份工作要在两个窗口里接着做，先让它们连到**同一个服务、同一个工作区**。一个 HOME 的本机端点一次服务一个根。只用 CLI 管理自己的 SQLite 库时，没有服务也能逐次独占打开。希望退出工作台后仍能连接，或让 Markdown 工作流持续运行，再选常驻服务。

| 现在要做什么 | 从哪里开始 |
| --- | --- |
| 临时试用或解压后打开工作台 | [用两个窗口接续练习](#用两个窗口接续练习)，由你决定何时停服，不改变登录设置 |
| 日常使用，登录后自动运行 | [核对安装来源](#从发行包安装到系统目录)，按需[启用用户单元](#登录时自动启动) |
| 更新了 CLI，工作台仍报版本不符 | [核对运行中的程序](#从旧版或其他渠道迁移)，再[诊断连接](#服务连不上或没有提醒) |
| 给其他账号或设备访问权 | 由库主配置 [TLS 和具名会话](../../docs/scope-authorization.md#同机跨账号与跨设备)。仅启用随包用户单元不会开放网络访问 |

本文以[核心 0.12.4](../../docs/release-0.12.4.md) 和 Desktop 0.17.0 为例，工作区 IPC 为 13。CLI、TUI、服务与 Worker 共用一个 `mcbtodo` 程序。旧安装请先看[配对与备份](../../docs/compatibility.md#已有工作区)。仍需 Desktop 0.10.1 的用户请保留[核心 0.9.1 与当时的库](../../docs/release-0.9.1.md)。

## 用两个窗口接续练习

Linux 的 [tar 包](../../distro/README.md#按平台安装)解压后，程序在 `usr/bin/mcbtodo`。把解压出的 `usr/bin` **绝对路径**放在每个 Bash 窗口的 PATH 最前。先在两边核对路径、版本和契约。

```bash
type -a mcbtodo
mcbtodo --build-info
```

第一项应是你选定的程序，两边 `version` 均为 `0.12.4`，`workspace_ipc` 均为 `13`，`workspace_contract` 均为 `segments-v2.plan-set-v2.vault-v1.errors-v1`。不一致就先调整 PATH。若同时安装了系统包，解压版可能和 `/usr/bin/mcbtodo` 同版但路径不同。

选择下表**一行**。第一次试用先按[影展首页](../../docs/first-project.md)或[文件库首页](../../docs/daily-loop.md)建临时库。每开一个新窗口，影展用 `read -r demo`，文件库用 `read -r notes_home`，粘贴原练习目录的绝对路径并按回车。按原页重新定义相应函数，不要重新初始化。目录丢失、函数未定义或显示其他库时停下。直接运行 `mcbtodo` 会沿用外层 HOME，也不要在练习目录安装用户单元。

| 练习和前提 | 第一窗口，保持前台运行 | 第二窗口，先查再打开 |
| --- | --- | --- |
| [SQLite 影展](../../docs/first-project.md#换到终端或桌面)，已完成并撤回 | `film serve` | `film workspace head` 的根应与原记录一致，未再写入时 `seq` 为 4。用 `film why 全片试放` 核对仍受阻，再用 `film tui` |
| [独立 Markdown 文件库](../../docs/daily-loop.md#准备默认工作区)，已执行 `notes_cli init` | `notes_cli serve` | `notes_cli next` 在空库提示 `No work is ready`。计时和日历分别用 `notes_cli timer status --json`、`notes_cli calendar --daemon --json` 查询 |

**计时空闲不能证明连对了库。** 两个没有计时的库都可能显示 `"state": "idle"`。用 `notes_env pwd` 对照记录的练习目录，再对照已知的日历标题和时段。例如刚做完[推迟半小时](../../docs/daily-loop.md#2-安排一个上午再把它推迟半小时)，在完成这项工作前，用 `notes_cli calendar --daemon --date 2026-12-18 --json` 应能查到「编写交付说明」和 09:30–10:30 的安排（练习时区 UTC）。看到其他库的工作就停下，重新核对目录和两个函数。

若第一窗口已在运行对应服务，直接用第二窗口核对。出现服务配置不一致时，在练习窗口用 `film doctor --json` 或 `notes_cli doctor --json` 看 `systemd_unit`。**显式指定 `--vault` 或临时 HOME 不能消除单元冲突。** 确认练习目录内没有其他服务持锁后，按表先启动对应的前台服务，再打开客户端。不要为了试用更换系统单元或停止日常服务。退出练习客户端后，在第一窗口按 Ctrl+C 结束你启动的前台进程。

## 工作台如何连接服务

本机所有者打开已有 SQLite 工作区时，交互式工作台先尝试连接。只有确认服务未运行，才会检查能否启动。工作台创建新库前也会检查单元。具名会话、认证失败、连到其他根或提交结果未知时不会自动启动或接管。写入中断后，先以原身份、原作用域和原请求编号[查回执](../../docs/error-contract.md)。

| 已核实的条件 | 启动与退出 |
| --- | --- |
| 有匹配的用户单元或随包单元，用户管理器在线，登录选择与请求根一致 | 请求 systemd 启动。关闭工作台后服务仍可运行 |
| 没有单元且无冲突，或单元文件匹配但用户管理器离线，或单元与管理器检查均通过但显式请求另一根 | 工作台尝试启动附着服务，不改变登录选择。发起窗口关闭后，持有同一服务凭据的其他工作台窗口可以继续使用，最后一份租约释放后服务退出 |
| 单元路径或模板不符、被屏蔽、有覆盖配置、加载状态不一致、管理器环境冲突或查询失败 | 停止自动启动，先[排查单元](#服务连不上或没有提醒)。不会仅因请求了另一根就忽略冲突 |

[启动逻辑](../../crates/client/src/desk/startup.rs)会为附着服务传入 `serve --vault PATH --attached` 和专用、阻塞、只读的匿名管道。终端、普通文件和命名管道都不能代替它。手动运行时不要加 `--attached`。并发首启时，仅附着子进程竞争状态锁失败会返回 75。客户端在原有 8 秒期限内等待，重新核对实际连接和身份，其他启动错误直接报告。

标准[用户单元](../../crates/platform/assets/mcbtodo-daemon.service)只运行 `mcbtodo serve`，默认只开放同一系统账号的本地套接字。空账户登录时不会建库。选定目录不可用、无法识别 SQLite 根或需要升级时，服务可能以状态 78 退出并停止自动重试。先找回挂载目录或核对格式。其他故障适用每分钟最多五次启动的限制。解决原因后再用 `systemctl --user reset-failed mcbtodo-daemon.service` 解除限制。

要跨账号访问，先确认并停止持有该根的服务，再由服务账号显式配置 TLS。只供同机使用时绑定回环地址。接收者用自己的账号和获发的会话文件。必须访问远端的 CLI 每次都要保留 `MCB_SESSION` 和 `--require-remote`，不加 `--vault`。管理权交接不改变服务账号。

## 从发行包安装到系统目录

**从这里起只处理你已确认的日常安装。** 以下命令会使用当前登录用户的环境和选定的根。请先退出临时练习，核对 HOME、安装位置和选择的工作区。持有成员票据时请联系库主，由服务账号操作。

- DEB、RPM 和 [Arch 系统包](../../distro/aur/README.md)将单元放在 `/usr/lib/systemd/user/mcbtodo-daemon.service`，运行 `/usr/bin/mcbtodo serve`。随包单元缺失时用原安装渠道修复，不能用用户单元掩盖。
- Linux tar 包中的单元也指向 `/usr/bin/mcbtodo`。仅在其他目录解压时，不要原样启用它。长期保留固定安装目录且没有冲突单元时，可按[用户安装](#通过-cargo-安装到当前用户)生成实际路径。
- [Nix 配方](../../distro/nix/README.md)使用本次构建的 store 绝对路径。更新 profile 后检查生效的单元和运行进程。仅更换 profile 不会重启服务。

## 通过 Cargo 安装到当前用户

新安装用 `cargo install --locked --version '=0.12.4' mcbtodo`。已有其他版本或安装渠道时先按[迁移步骤](#从旧版或其他渠道迁移)处理。用 `type -a mcbtodo` 核对路径后，仅当你希望 systemd 管理这份程序时执行 `mcbtodo service install`。

命令会报告单元位置。默认写入 `~/.config/systemd/user/mcbtodo-daemon.service`，设置了绝对路径 `XDG_CONFIG_HOME` 时写入其下的 `systemd/user/`。它保留匹配文件，遇到不同内容、屏蔽或覆盖设置会停下，不会启用或启动服务。管理器离线时只能核对文件。路径含空格时让命令生成转义，`serve` 始终是独立参数。

## 登录时自动启动

先确认这是自己的日常库。首次创建 SQLite 库可运行 `mcbtodo tui` 核对目录并确认，或在已核实的空位置运行 `mcbtodo workspace init 我的工作`。已有库跳过创建。SQLite 库先记录 `mcbtodo workspace head`。退出临时客户端或前台服务，保留自定义策略。

1. 以日常登录用户运行 `systemctl --user daemon-reload`，按[路径检查](#从旧版或其他渠道迁移)核对 `FragmentPath`、`DropInPaths` 和 `ExecStart`。
2. 只想本次启动，运行 `systemctl --user start mcbtodo-daemon.service`。确定希望每次登录运行，才用 `systemctl --user enable --now mcbtodo-daemon.service`。
3. 核对 `MainPID` 和实际程序。SQLite 库用 `mcbtodo workspace status` 对照 `head` 的根、世代和进度，再查 `mcbtodo today`。仅在**日常 Markdown 库**使用 `mcbtodo timer status --json` 和 `mcbtodo calendar --daemon --json`。在临时库接续时请回到[两窗口练习](#用两个窗口接续练习)，两条命令都要用 `notes_cli`。

临时停服用 `systemctl --user stop mcbtodo-daemon.service`，取消登录自启并停止用 `systemctl --user disable --now mcbtodo-daemon.service`。取消自启后，工作台仍可按需请求启动匹配单元。

## 从旧版或其他渠道迁移

先核对终端、磁盘单元、管理器加载的命令和运行中的进程。替换磁盘文件不会切换已经运行的服务。旧客户端连接新服务可能只看到 IPC JSON 错误，新客户端连接旧服务会报协议版本不符。以下只读命令用于本机检查，单元、参数和日志可能含私人配置，请勿原样公开。

```bash
type -a mcbtodo
readlink -f "$(type -P mcbtodo)"
mcbtodo --build-info
systemctl --user show mcbtodo-daemon.service -p FragmentPath -p DropInPaths -p ExecStart -p MainPID
systemctl --user cat mcbtodo-daemon.service
pid=$(systemctl --user show mcbtodo-daemon.service -p MainPID --value)
if [ "${pid:-0}" -gt 0 ]; then
  readlink "/proc/$pid/exe"
  tr '\0' '\n' < "/proc/$pid/cmdline"
fi
```

1. 让计时和工作流收尾，核对未决写入。用匹配的旧客户端记录 SQLite 的 `workspace head`、请求编号和原回执。退出附着客户端，停止原前台或托管服务。按[备份与迁移](../../docs/migration.md)私下保存完整原库（含隐藏目录、仍存在的 WAL 和共享内存文件）、配置、单元、覆盖设置与旧安装包。
2. 确认安装文件归属，遇到来源不明的同名文件或悬空链接就停下。用原包管理器升级，手动安装则用新目录。核对全部客户端的 IPC 与完整契约。0.11.0 正常 SQLite 库可原地打开。更早格式只对[支持的来源](../../docs/release-0.12.md#可转换的-sqlite-工作区)做离线转换，先在新目录核对历史、授权和登录状态。
3. 用 `mcbtodo doctor --json` 查 `systemd_unit`。用户单元会遮蔽随包单元。如果它只指向旧程序，先备份到单元搜索路径之外，再移开已确认的旧单元。有自定义参数、环境、屏蔽设置或覆盖文件时逐项保留和复核。系统包使用随包单元，固定目录安装按需生成用户单元。
4. 重新加载管理器，按[原有启用策略](#登录时自动启动)启动并再次检查。程序路径末尾出现 `(deleted)` 时先停止旧进程。若 `MainPID` 为 0，不能仅凭一次查询成功判断已切换，CLI 也能离线读取 SQLite。
5. 确认新服务可用后，通过原安装渠道清理归属明确的旧版 `mcbtodo-daemon` 和 `mcbtodo-worker`。保留工作区、个人配置、回执和回退需要的安装包。

### 切换后只向前写入

有疑问先停写、停服，保全最新目录和所有请求 ID。未转换格式时，用新版 `workspace head` 与切换前记录逐项比对。产生新世代时，以转换核验后的游标为基准。仅当确认没有新写入或未决操作，才可[回退](../../docs/release-0.12.md#升级和回退)。另存新目录，在独立位置恢复旧快照、旧程序、单元和设置。旧程序只打开原快照。

**已有新写入或无法确认进度时，禁止原地降级。** 保留两边的数据。用当前版本在离线副本和服务重启后分别核对 `workspace head` 的全部字段、`workspace receipt 请求ID` 的完整回执与 `next --ids` 的就绪项。沿用原身份、作用域和路径，未知结果不得自动重发。外部执行还应核对实际效果。

### 从 Cargo 切换到 AUR

先按上面的步骤检查用户单元。切换后 `FragmentPath` 应指向 `/usr/lib/systemd/user/mcbtodo-daemon.service`。若 PATH 仍优先找到旧 Cargo 程序，确认归属后再调整。跨协议时按[当前 AUR 说明](../../distro/aur/README.md#升级到-ipc-13)一起升级核心和桌面。

## 切换工作区或升级

先确认原库的客户端和服务已停止，升级前完成备份。对本机已有 SQLite 根，用 `mcbtodo --vault PATH workspace use` 保存登录选择，PATH 换成核实过的绝对路径。单次 `--vault` 查询不会更换登录选择。只想临时指定根，请在每个窗口[沿用同一路径](../../docs/workspace-resident.md#开始使用)。若做过格式转换，不要让两份库并行接收新写入。重新打开工作台或按原策略恢复常驻。

Markdown 工作流 Worker 默认一个槽位，可设为 1–4，重启服务后生效。重启前已开始、结果不明的工作先[核对执行和恢复记录](../../docs/workflows.md)。

## 服务连不上或没有提醒

在**日常服务账号**下运行 `mcbtodo doctor --json`。Linux 上它检查本机路径、用户单元和监听器。对 SQLite 只查清单和文件元数据，不打开数据库，也不向工作区服务发送请求。先看 `checks` 中的 `daemon` 和 `systemd_unit`，不要只看顶层 `ok`。

| 现象 | 下一步 |
| --- | --- |
| `daemon` 为 `offline` | 没有套接字。离线读 SQLite 可以正常工作，需要多窗口时先核对根和服务 |
| `systemd_unit` 为 `skipped` | 没找到单元。选[前台服务](#用两个窗口接续练习)或固定安装 |
| `systemd_unit` 为 `warning` | 区分文件匹配但管理器离线、另一个根、路径冲突或覆盖设置。按提示查有效单元，解压试用先走前台服务 |
| `Failed to connect to bus` 或 `203/EXEC` | 前者检查是否登录目标用户的会话。后者检查 `ExecStart`、执行权限和架构 |
| 状态目录权限错误、缺少凭据、其他根持锁 | `~/.mcbtodo/state` 应由本人持有，权限 `0700`。确认实际持有者和目录，不要删锁、手建 `.owner` 或重建库 |
| 有提醒记录却没收到桌面通知 | Markdown 用 `mcbtodo notifications --reminders` 查记录。练习库用 `notes_cli notifications --reminders`。`notification_desktop` 为 `skipped` 时缺会话总线，`warning` 时检查 `notify-send`。实际投递取决于服务进程环境 |

需要看管理器的退出原因，用 `systemctl --user status mcbtodo-daemon.service` 和 `journalctl --user-unit mcbtodo-daemon.service -b -n 50`。安装、诊断和工作台共用[单元检查](../../crates/platform/src/service.rs)，包括服务来源、覆盖配置、管理器 HOME、委派会话、加载状态和运行参数。检查不改写单元，也不重载管理器。

[完整源码检出](../../CONTRIBUTING.md)的维护者可在 Linux 与 Bubblewrap 环境执行 `cargo xtask release-check --sandbox` 验证归档安装、服务重启和卸载后数据保留。另有 `cargo xtask smoke-systemd`，它会访问真实用户管理器，创建临时服务验证计时跨窗口延续、日历写入、重启和视图恢复。只在允许此操作的测试环境运行。

[返回手册](../../docs/README.md)
