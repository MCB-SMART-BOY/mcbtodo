# 在 Scope Shell 里协作

从根开始用 `mcb shell`。在会话中用 `/whoami` 核对 User、Scope、权限和输入方式。用 `/scopes` 看目录，`/scope 编辑部` 进入子范围，`/next` 找到下一步。`/exit` 或输入结束即可离开。TUI 与 GUI 也有独立的会话页面，工作台按 `Ctrl+L` 进入，`Ctrl+S` 选择范围。完整的计划编辑、时间轴和跨日操作见[今日工作台](workspace-desk.md)。

## 先决定谁要对这次操作负责

| 目的 | 操作 | 工作区记录的主体 |
|---|---|---|
| 自己用键盘、命令或脚本操作 | 在同一个会话发出命令 | 当前 User |
| 借助程序生成建议，稍后换另一个程序 | `/agent due` 后显式 `/ask`，再用 `/agent local` 关闭 | 仍是当前 User。保存的建议会带有输入来源 |
| 另一个人或 Agent 自主行动 | 分配独立 User、会话和授权，经 CLI、TUI、GUI 或 MCP 接手 | 该 User。它能起草，也能拥有决策权或直接执行 |
| 允许对方再委托一部分能力 | 签发含 `delegate` 的授权，要求对方指明依据 | 签发、委托和后续操作各自归属于实际操作者 |

User 只有一套身份。是否由人操作、当前用了哪个模型、通过哪种接口输入，都不能推出权限。同一个 User 可同时开多个会话。把别人的票据交给程序会让程序以票据对应的身份行动。需要分别撤权、分别归责时，请分开签发。

每个 Scope 都有可进入的操作环境，包括根。在同一客户端里切换范围时，焦点、日期、输入内容、当前计划和所选程序按范围保存，待确认的动作取消。进程退出会丢弃这些本地状态。User、授权、具名会话状态、共享计划、提交和撤回记录随工作区保存。进入一个范围无需启动对应的常驻进程，也无法通过会话执行任意系统命令。

## 十分钟演练

在 Linux 源码目录使用当前 stable Rust 和 jq。以下示例在子 Shell 内创建隔离的 HOME，退出时只停止本次启动的 Daemon。使用新的空库，旧实验库与当前 SQLite 契约不通用。示例无需网络模型或模型密钥。

```sh
cargo build --locked --release -p mcbtodo -p mcbtodo-daemon
cargo build --locked --release -p mcbtodo-client --example scope_due
bin="$(cargo metadata --no-deps --format-version 1 | jq -er .target_directory)/release"
(
  set -eu
  export PATH="$bin:$PATH"
  export HOME="$(mktemp -d)"
  export XDG_CONFIG_HOME="$HOME/.config"
  unset MCB_SESSION
  echo "$HOME"
  umask 077
  mkdir -p "$HOME/.config/mcbtodo"
  printf '[agents.due]\nprogram = "%s/examples/scope_due"\n' "$bin" > "$HOME/.config/mcbtodo/shell-agents.toml"
  mcb workspace init 工作室
  mcbtodo-daemon >"$HOME/daemon.log" 2>&1 &
  pid=$!
  trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
  for i in {1..100}; do
    if printf '/exit\n' | mcb shell >/dev/null 2>&1; then break; fi
    sleep 0.05
  done
  mcb add 检查日历同步 --ids
  s=$(mcb workspace scope 编辑部 | jq -er '.created[0]')
  mcb --scope "$s" add 校对报告 --ids
  mcb --scope "$s" add 发送报告 --after 校对报告 --ids
  lead=$(mcb user add 夏 | jq -er .id)
  peer=$(mcb user add 岚 | jq -er .id)
  g=$(mcb --scope "$s" grant "$lead" --rights read,draft,delegate | jq -er .id)
  a=$(mcb --scope "$s" session open "$lead" --out "$HOME/lead" | jq -er .id)
  b=$(mcb --scope "$s" session open "$peer" --out "$HOME/peer" | jq -er .id)
  MCB_SESSION="$HOME/lead" mcb grant "$peer" --via "$g" --rights read,draft
  printf '/whoami\n/agent due\n/focus 校对报告\n/ask --focus 明天截止\n/review\n/agent local\n/exit\n' |
    MCB_SESSION="$HOME/peer" mcb shell --date 2026-12-19 | jq -r '.message // .error'
  mcb revoke "$g"
  MCB_SESSION="$HOME/peer" mcb whoami
  mcb session close "$a"
  mcb session close "$b"
  mcb --scope "$s" shell --date 2026-12-19
)
```

岚会看到“校对报告”由未设置截止日变为 2026-12-20 的**只读预览**。撤销夏的上游授权后，岚仍能核对自己的身份，权限集合变空。关闭会话后，对应票据也失效。草稿仍在编辑部。

最后一个命令以所有者进入编辑部。输入 `/plan 1` 和 `/review`，核对差异再输入 `/confirm`。再次 `/review` 查看撤回差异，确认后撤回。选中 `/focus 校对报告`，执行 `/done`，应看到解锁“发送报告”。`/exit` 返回原终端。管道模式每条输入返回一行 JSON，失败时为 `ok=false` 及 `error`，后续输入仍会处理，脚本应检查每条回复。`/exit` 无回复。

## 授权与撤权

工作区初建时有一个本机所有者。它可以创建 User、签发或关闭会话、管理全部授权和查看审计。这个管理地位与人的身份无关。其他 User 通过票据进入，默认没有工作权限。授权精确到一个 Scope，每份都包含 `read`。

| 权限 | 可执行的操作 |
|---|---|
| `read` | 查看绑定范围的工作和计划，检查本人持有或签发的有效授权 |
| `draft` | 保存新的共享草稿 |
| `decide` | 调整已有计划、采纳选中行、撤回已采纳计划。必须重新核对当前预览 |
| `write` | 直接提交范围内的日常变更，包括完成工作。直接修改与计划决策分别授权 |
| `delegate` | 以一个有效的父授权为依据再授权，或撤销自己签发的子授权 |

- 所有者用 `mcb user list`、`mcb session list`、`mcb grants` 查看事实。省略 `--scope` 签发时默认根。`mcb session close ID` 只关闭那个会话。`mcb revoke ID` 切断一条授权路径。其他独立路径仍可用。检查后代的有效性须沿父链回溯，不能只看该行的 `revoked`。
- `--via` 必须指向一份包含全部拟委托权利且具备再委托权的同范围授权。两份权限不能拼起来转授。拒绝重复主体和超过 32 份授权的路径。已经失效的父链不会因另行签发相似授权而恢复。
- 具名会话固定到一个范围，只读写直接归属的工作。父子关系、收录、跨范围引用均不授予权限。范围外前置依然阻塞工作。所有者在明确选择的范围内也可使用直接收录的工作。所有者未限定范围的 CLI 和 MCP 可查全库，Shell、TUI、GUI 默认进入根。根范围与全库概览的集合可能不同。
- 预览证明约束本次决定对应的差异。每次执行仍要有当前权限。即使旧请求已经成功，重试也要通过身份、范围和权限检查。授权提交进入与工作提交相同的 Meros Runtime 分区，按处理顺序生效。撤权无法追回已读信息或自动撤销先前合法的提交。
- `mcb audit --after 0 --limit 100` 按提交序号读取回执。`actor` 记录 User、会话、范围、授权依据和输入标签。`effect` 标明相关管理或计划变更。输入标签和计划来源用于解释，不能证明实际由哪个模型操作。审计不收录普通对话、读取和失败尝试。

## 两种 Agent 接入方式

**独立行动**。给 Agent 分配独立 User，并将 `MCB_SESSION` 指向为它签发的票据。验证 `mcb whoami` 或 MCP 的 `daily_whoami`。可以从 `MCB_SESSION="$HOME/peer" mcb mcp serve` 开始，开放读取和创建草稿。`--allow-plan-decisions` 额外开放决策工具，`--allow-work-changes` 开放直接工作提交。工具范围与工作区的有效授权需要同时满足。举例来说，只持有 `read,decide` 的 Agent 可以采纳他人计划，不能自行直接修改工作。具体工具见 [MCP 手册](mcp-daily.md)。

**切换当前输入程序**。上面的[纯 Rust 示例](../crates/client/examples/scope_due.rs)读取工作台日期，生成建议。可以把程序替换成接入模型的适配器，或配置多个名字。文件在设备的 `~/.config/mcbtodo/shell-agents.toml`，目录权限 0700，文件 0600。仅配置本机信任的程序。

```toml
[agents.due]
program = "/absolute/path/to/scope_due"
args = []
timeout_ms = 5000
```

1. `/agent` 列出程序，`/agent due` 选择。名字为 1 至 32 个 ASCII 字母、数字、下划线或短横线，`local` 保留。配置变化后须重新选择。普通文字留在客户端。`/ask 帮助` 只发送 `{"prompt":"帮助"}`。
2. `/focus 校对报告` 后输入 `/ask --focus 明天截止`。同名工作应指定 UUID。输入额外包含 `date`、`timezone` 及 `focus` 的标题、截止日、时间块和就绪状态。程序收不到完整工作台、会话票据、继承的环境变量或对话历史。发送前后都校验当前身份和可读性，分享焦点时还核对工作区游标。等待期间撤权或版本变化时，过期回复不会成为草稿。
3. 使用标准输入和标准输出，每次一份 JSON。回复可为 `{"message":"已核对"}` 或 `{"message":"建议明天截止","edits":[{"action":"due","date":"2026-12-20"}]}`。仅 `--focus` 接受编辑，最多三项。另支持 `{"action":"edit","title":"新标题"}`、`{"action":"clear"}` 清除截止日、`{"action":"schedule","start":"2026-12-19T09:00","end":"10:00"}`。目标由工作台绑定，拒绝指向其他对象。回复文字中的命令不会执行。非空修改保存为一份新草稿，申请者仍需 `draft`。
4. 配置、发出和接收的内容各上限 64 KiB，单条会话输入最多 4096 字节。`timeout_ms` 为 1 到 60000 毫秒，默认 5000。Linux 每轮直接启动一个进程，使用空临时目录，按进程组清理。慢程序会占用发起调用的时间。当前未实现流式输出、常驻模型进程管理或跨客户端聊天记录同步。

## 设备、恢复与信任范围

具名票据保存在 Vault 外的私有文件，工作区只保留校验值和会话状态。票据先写盘再登记，已有文件不会被覆盖。若登记出错或答复丢失，文件可能已经存在。先用 `mcb session list` 核对，必要时按会话 ID 关闭。授权命令丢失答复时查 `mcb grants` 与审计，重新运行命令可能签发第二条独立路径。

票据绑定根、世代、会话和范围。保留原票据可以在同根同世代重启后继续。替换文件不会改变已连接客户端的身份，换 User 请重连。无效票据、服务离线或会话关闭会导致具名请求失败。所有者使用本机 Daemon 每次启动更新的凭据，具名客户端不走所有者的离线写入路径。

**目前适用于同一设备上相互信任的程序。** 能直接访问本机所有者文件或数据库的程序，也能绕过具名入口。清空环境变量不能隔离同一系统账户的文件和网络访问。不要将不受信任的程序作为本机输入程序。当前没有提供跨设备身份认证、远程授权、凭据同步和恶意程序隔离。

## 如何复验

```sh
cargo xtask smoke shell
cargo xtask bench scope-shell --authority --samples 12
cargo run --locked --release -p mcbtodo-xtask -- bench scope-shell --samples 32
```

可用 `TMPDIR` 选择一个可写的短路径，便于在不同卷上复验。使用 Unix 域套接字，过长路径会失败。`smoke shell` 创建一次性 HOME，启动真实 CLI、Daemon 和 MCP 进程，用 Rust 测试程序检查输入与撤权。TUI 和 GUI 单独用 `cargo xtask smoke tui`、`cargo xtask smoke gui` 验证。SQLite 测试另行在撤权 COMMIT 前后终止子进程，检查重启后的授权链。

当前开发树以 Linux 为目标，依赖本机文件锁、私有权限、Unix 域套接字、SQLite WAL 和同步写入。Vault 与基准都不要求 Btrfs。2026-12-19 在 Linux aarch64 本地卷、临时 ext4 虚拟磁盘及内核 `ntfs3` 挂载的 NTFS 虚拟磁盘上，`smoke shell` 均通过。虚拟机里以普通用户运行，NTFS 测了指定 uid、gid 以及另加 `dmask=0077,fmask=0177` 两种挂载。这里只验证功能，未模拟硬件掉电，未验证 NTFS-3G、网络盘或 Windows 原生运行。

### 局部计算和延迟

为每个 `(User, Scope)` 索引直接授权。核对有效性只沿候选授权回溯父链。撤权写入一个事实，后代无需批量重写。代价随本主体在该范围的候选数量、授权深度和索引查找变化。启动时从持久事实重建索引。列出全部授权、所有者查找、跨范围汇总和部分计划检查仍可能随数据规模增长。焦点请求仍使用整个根的游标，无关修改也可能使建议需要重试。

2026-12-19，Linux aarch64，Rust 1.100.1，release。进程内用 `Head` 请求隔离权限检查，包含工作区持有状态检查和响应构造，排除客户端传输。每组预热后取 12 个样本，每个样本 64 次的均值，下表取样本中位数。索引和消除重复检查一起改动，不能将全部收益归因于索引。

| 无关授权数 | 允许，修改前 → 修改后，微秒 | 拒绝，修改前 → 修改后，微秒 |
|---:|---:|---:|
| 0 | 12.99 → 6.67 | 6.59 → 6.75 |
| 256 | 12.97 → 6.71 | 6.85 → 6.54 |
| 4096 | 17.14 → 6.55 | 11.17 → 6.54 |

端到端测量用本机 Btrfs，32 次新建工作区，每次一个子范围、一项工作，轮换三个预热后的 MCP 客户端。单位为毫秒，给出中位数和第 95 百分位。表中三个主体的差异与复测波动接近，不能据此给授权方式排速度名次。

| 路径 | 读取 | 持久改名 | 撤权后读取被拒绝 |
|---|---:|---:|---:|
| 所有者 | 1.14 / 2.32 | 9.85 / 12.93 | 不适用 |
| 直接授权 | 1.24 / 2.04 | 10.54 / 13.00 | 1.31 / 2.28 |
| 再委托一次 | 1.16 / 2.19 | 10.50 / 13.11 | 1.33 / 2.44 |

同次的 Shell `/next` 为 1.34 / 2.51，`/agent reader` 为 0.82 / 1.69，`/ask read` 为 5.19 / 7.93。最后一项包含启动本地 Rust 程序，不含模型推理和联网。撤销父授权的 CLI 含冷启动和退出，为 16.94 / 19.77。审计取两条提交时，在中间插入 4096 条未产生提交的回执，SQLite 虚拟机步数仍为 44。详见[实测入口](../xtask/src/journeys/shell.rs)、[应用校验](../crates/application/src/workspace/access.rs)、[授权链](../crates/domain/src/workspace/access.rs)和[存储测试](../crates/storage-sqlite/src/workspace/tests.rs)。
