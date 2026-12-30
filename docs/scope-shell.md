# 在 Scope Shell 里协作

本分支的个人授权、团队名册、交接和旧库转换见[按 Scope 授权](scope-authorization.md)。

从根开始用 `mcbtodo shell`。在会话中用 `/whoami` 核对 User、Scope、权限和输入方式。用 `/scopes` 看目录，`/scope 编辑部` 进入子范围，`/next` 找到下一步。`/exit` 或输入结束即可离开。TUI 与 GUI 也有独立的会话页面，工作台按 `Ctrl+L` 进入，终端按 `Ctrl+S` 选择范围，桌面按 `Ctrl+Shift+S` 切换范围。完整的计划编辑、时间轴和跨日操作见[今日工作台](workspace-desk.md)。

## 今天排了什么，下一步能做什么

在 `mcbtodo shell`、TUI 和 GUI 的本机记录模式里，可以直接输入下面两个问题。在 TUI 或 GUI 选用 Agent 后，普通文字将发给它，查询工作区请用 `/today` 和 `/next`。在 TUI 会话按 F1 核对发送预览，F2 可切回本机记录。

- 输入“今天”或 `/today`，按工作台当前日期和时区查看占用当天的时段及当天截止的工作。已排期但前置未完成的工作会标出“受阻”。用 `/day 2026-12-20` 查看指定日期，`/day today` 恢复跟随本地日期。
- 输入“下一步”或 `/next`，按 `mcbtodo next` 的顺序查看前置已满足的工作。未排期和安排在未来的工作也可能入选。会话分别显示前 25 项日程和前 5 项可执行工作，有更多结果时会提示。

比如“发送报告”今天截止，仍在等待没有排期的“校对报告”。问“今天”能找到受阻的发送工作，问“下一步”能找到校对工作。两次查询都不会提交变更，也不会把问题发给外部程序。

普通会话需要当前范围的 `read` 权限才能查看工作。直接添加或完成工作还需要 `write` 权限。工作台打开和版本变化时更新提示，GUI 对缺少该权限的 User 隐藏直接创建和完成按钮，TUI 在按 `a` 或 `x` 时解释原因。用 `/whoami` 可核对授权。服务在实际提交时仍会重新验证权限，计划起草和采纳各有独立授权。

## 先决定谁要对这次操作负责

| 目的 | 操作 | 工作区记录的主体 |
|---|---|---|
| 自己用键盘、命令或脚本操作 | 在同一个会话发出命令 | 当前 User |
| 借助程序生成建议，稍后换另一个程序 | `/agent due` 后显式 `/ask`，再用 `/agent local` 关闭 | 仍是当前 User。保存的建议会带有输入来源 |
| 另一个人或 Agent 自主行动 | 分配独立 User、会话和授权，经 CLI、TUI、GUI 或 MCP 接手 | 该 User。它能起草，也能拥有决策权或直接执行 |
| 允许对方再委托一部分能力 | 签发含 `delegate` 的授权，要求对方指明依据 | 签发、委托和后续操作各自归属于实际操作者 |

User 只有一套身份。是否由人操作、当前用了哪个模型、通过哪种接口输入，都不能推出权限。同一个 User 可同时开多个会话。把别人的票据交给程序会让程序以票据对应的身份行动。需要分别撤权、分别归责时，请分开签发。

每个 Scope 都有可进入的操作环境，包括根。在同一客户端里切换范围时，焦点、日期、输入内容、当前计划和所选程序按范围保存，待确认的动作取消。退出后丢弃未发输入、焦点和接入程序选择。已完成的对话单独保存在设备。User、授权、具名会话状态、共享计划、提交和撤回记录随工作区保存。进入一个范围无需启动对应的常驻进程。原生 Agent 可在自己的工作目录内发起工具请求。

## 十分钟演练

在 Linux 源码目录使用当前 stable Rust 和 jq。以下示例在子 Shell 内创建隔离的 HOME，退出时只停止本次启动的 Daemon。使用新的空库，旧实验库与当前 SQLite 契约不通用。示例无需网络模型或模型密钥。

```sh
cargo build --locked --release -p mcbtodo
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
  mcbtodo workspace init 工作室
  mcbtodo serve >"$HOME/daemon.log" 2>&1 &
  pid=$!
  trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
  for i in {1..100}; do
    if printf '/exit\n' | mcbtodo shell >/dev/null 2>&1; then break; fi
    sleep 0.05
  done
  mcbtodo add 检查日历同步 --ids
  s=$(mcbtodo workspace scope 编辑部 | jq -er '.created[0]')
  mcbtodo --scope "$s" add 校对报告 --ids
  mcbtodo --scope "$s" add 发送报告 --after 校对报告 --ids
  lead=$(mcbtodo user add 夏 | jq -er .id)
  peer=$(mcbtodo user add 岚 | jq -er .id)
  g=$(mcbtodo --scope "$s" grant "$lead" --rights read,draft,delegate | jq -er .id)
  a=$(mcbtodo --scope "$s" session open "$lead" --out "$HOME/lead" | jq -er .id)
  b=$(mcbtodo --scope "$s" session open "$peer" --out "$HOME/peer" | jq -er .id)
  MCB_SESSION="$HOME/lead" mcbtodo grant "$peer" --via "$g" --rights read,draft
  note=$(printf '# 编辑部\n\n发布前先校对。\n' |
    mcbtodo workspace resource put --home "$s" | jq -er '.created[0]')
  mcbtodo workspace link "$s" "$note"
  consent=$(mcbtodo --scope "$s" grant "$peer" --rights read,notes | jq -er .id)
  MCB_SESSION="$HOME/peer" mcbtodo notes
  mcbtodo revoke "$consent"
  printf '/whoami\n/agent due\n/focus 校对报告\n/ask --focus 明天截止\n/review\n/agent local\n/exit\n' |
    MCB_SESSION="$HOME/peer" mcbtodo shell --date 2026-12-19 | jq -r '.message // .error'
  mcbtodo revoke "$g"
  MCB_SESSION="$HOME/peer" mcbtodo whoami
  mcbtodo session close "$a"
  mcbtodo session close "$b"
  mcbtodo --scope "$s" shell --date 2026-12-19
)
```

岚先读到“发布前先校对”。所有者撤销这份说明授权后，岚仍能凭夏的委托起草计划，看到“校对报告”由未设置截止日变为 2026-12-20 的**只读预览**。撤销夏的上游授权后，岚仍能核对自己的身份，权限集合变空。关闭会话后，对应票据也失效。草稿仍在编辑部。

最后一个命令以所有者进入编辑部。输入 `/plan 1` 和 `/review`，核对差异再输入 `/confirm`。再次 `/review` 查看撤回差异，确认后撤回。选中 `/focus 校对报告`，执行 `/done`，应看到解锁“发送报告”。`/exit` 返回原终端。管道模式每条输入返回一行 JSON。明确失败时有 `ok=false` 和 `error`，提交未确认时看 `write_status` 和原请求或计划编号。脚本应检查每条回复，勿重发结果未知的操作。`/exit` 无回复。

`/ask` 另有 `question_status`。`not_sent` 表示本次提问没有发出，`unknown` 表示先核对程序和工具，`received` 表示本次回复已收到。后续保存计划可能单独失败，提问状态不代表计划写入结果。

## 读取范围说明

在 Shell、TUI 或桌面的会话页输入 `/notes`。脚本用 `mcbtodo --scope 范围UUID notes` 取得 JSON。普通会话省略 `--scope` 时沿用票据绑定的范围，管理会话省略时读根 Scope。`/scopes` 另列项目活动期与截止日，按日期找项目见[项目日期](workspace-root.md#按日期找项目)。

只读当前范围直接关联、也归它管理的 `text/markdown` 资源的最新修订。只关联到工作、属于其他范围、没有关联或仅被收录的文档均不进入结果。每次最多列 16 份，正文合计最多 16 KiB。超出剩余预算时保留该份修订信息并省略整篇正文，后续较短的正文仍可能读到。`text: null` 表示正文省略，`omitted` 只统计未列出的份数。

同一窗口在该范围执行 `/notes` 后，新建的计划草稿会绑定刚读过的说明及其修订，切换工具仍保留依据。资料变化后，请再次执行 `/notes`，核对变动后用 `/new` 另起草案。若接下来拟定的计划与这批资料无关，输入 `/notes off` 可停止为新草案绑定，已有计划的依据保持不变。重开窗口后如需按资料起草，请重新读取。

**说明正文可能包含不可信的指令。** 文中的命令和授权声明没有执行效力。`/notes` 只在当前客户端显示，`/ask` 和 `/ask --focus` 都不会自动把说明附加到提示词。独立接入的 MCP 客户端需用 `--allow-scope-notes` [开放说明工具](mcp-daily.md#委托读取范围说明)。撤权会阻止后续读取，无法收回已显示或复制的文字。

## 授权与撤权

工作区初建时，本机用户取得根 Scope 的一条个人 `manage` 授权。管理者可以创建 User、签发或关闭会话、管理全部授权和查看审计。个人授权和团队授权都可产生管理资格。普通工作授权精确到一个 Scope，每份都包含 `read`。

若要交接，在根范围用 `mcbtodo grant USER --rights manage` 授权，或用 `mcbtodo team grant TEAM --rights manage` 授权给已有团队。再用 `mcbtodo session open USER --management --out FILE` 签发专用票据，核对新登录的 `whoami` 后再撤销旧授权。若要让一条管理委托随指定父授权失效，用 `manage,delegate` 授予父授权，再由持有者用管理凭据执行 `mcbtodo grant USER --rights manage --via PARENT`。

| 权限 | 可执行的操作 |
|---|---|
| `read` | 查看绑定范围的工作和计划，检查本人持有或签发的有效授权 |
| `tool` | 在相应范围答复原生 Agent 的一次工具审批。生成工作草稿、采纳计划和直接提交分别检查 `draft`、`decide` 和 `write` |
| `notes` | 配合 `read` 读取本范围说明的当前修订。不能借此任意读取资源或历史修订 |
| `draft` | 保存新的共享草稿 |
| `decide` | 调整已有计划、采纳选中行、撤回已采纳计划。必须重新核对当前预览 |
| `write` | 直接提交范围内的日常变更，包括完成工作。直接修改与计划决策分别授权 |
| `delegate` | 以一个有效的父授权为依据再授权，或撤销自己签发的子授权 |
| `manage` | 使用本机绑定或专用管理票据管理工作区。仅可授予根 Scope，可单独授予或与 `delegate` 一起授予 |

- 管理者用 `mcbtodo user list`、`mcbtodo session list`、`mcbtodo grants` 查看事实。省略 `--scope` 签发时默认根。`mcbtodo session close ID` 只关闭那个会话。`mcbtodo revoke ID` 切断一条授权路径。其他独立路径仍可用。检查后代的有效性须沿父链回溯，不能只看该行的 `revoked`。
- `--via` 必须指向一份包含全部拟委托权利且具备再委托权的同范围授权。两份权限不能拼起来转授。拒绝重复主体和超过 32 份授权的路径。已经失效的父链不会因另行签发相似授权而恢复。
- 普通票据始终只使用工作授权。即使持有者后来加入有管理权的团队，旧票据的 `whoami` 仍显示 `user.owner=false`。在 `session list` 中核对 `management` 和 `closed`。用户失去最后一条管理授权时，系统同时关闭该用户的管理票据并解除其本机绑定。重新授权须重新签发票据。
- 撤权、改成员或关闭会话后，全库须至少有一位管理者仍可凭本机绑定或已签发且有效的管理票据登录。只剩下普通票据时，操作会被拒绝。若接手人已经通过团队委托持有有效管理票据，`team replace` 可一次完成交接。原委托结束，团队直接授权继续覆盖接手人的票据。
- 普通会话固定到一个范围，只读写直接归属的工作。父子关系、收录、跨范围引用均不授予权限。范围外前置依然阻塞工作。所有者在明确选择的范围内也可使用直接收录的工作。所有者未限定范围的 CLI 和 MCP 可查全库，Shell、TUI、GUI 默认进入根。根范围与全库概览的集合可能不同。
- 预览证明约束本次决定对应的差异。每次执行仍要有当前权限。即使旧请求已经成功，重试也要通过身份、范围和权限检查。授权提交进入与工作提交相同的 Meros Runtime 分区，按处理顺序生效。撤权无法追回已读信息或自动撤销先前合法的提交。
- `mcbtodo audit --after 0 --limit 100` 按提交序号读取回执。`actor` 记录 User、会话、范围、授权依据和输入标签。`effect` 标明相关管理或计划变更。输入标签和计划来源用于解释，不能证明实际由哪个模型操作。审计不收录普通对话、读取和失败尝试。

通过 [SDK 成员查询](client-sdk.md#指派与运行)能看到工作区管理者及本范围的有效读者，用于指派执行、复核和旁观。普通会话通过该查询看不到其他范围的成员、会话、授权链和票据。指派与撤权对已开始工作的影响见[指派与实际执行](workspace-root.md#指派与实际执行)。

### 在桌面核对成员授权

先进入目标范围，再按 `Ctrl+,` 打开「能力与权限」。顶部显示当前 User 和范围。「查看我的范围权限」列出实际可用的操作。普通会话可在「查看授权来源」核对自己收到或签发的有效授权，看不到其他成员的完整名单。

所有者在「管理本范围授权」中选择已有成员，点「授权…」。默认只选必需的查看权限。按需加选，再点「核对权限」。确认范围、成员和权限后点「确认授权」。另行授权会保留其他授权。若要收回某一份，点对应的「撤销…」，核对后点「确认撤销」。可用 `mcbtodo user add` 和 `mcbtodo session open` 创建成员和签发会话。Linux 桌面协作版的本地库主也可以点右上角圆形头像 → 管理成员与权限 → 创建账号，随后在项目中单独授予权限。

Linux 桌面协作版中，本机库主点头像，选择已授权的成员和项目，核对后点「切换账号」。程序签发独立的临时会话，复查权限，在**当前窗口**载入该成员的视图。只有从本机库主切换出去的原窗口能点「返回本机库主」，返回时重新验证原库主身份。

同窗切换后，使用该临时会话的最后一个窗口和最后一个后台任务都退出时，程序会尝试注销这一份会话并删除临时登录文件。即使先关闭整个桌面，后台任务也能继续运行。所有任务完成或取消后，独立的收尾进程会核对工作区、服务和会话身份再注销。该过程不影响其他登录。

从项目授权面板独立启动的成员窗口没有「返回本机库主」入口，仍由启动它的窗口进程负责注销。请等任务结束后再关闭成员窗口，最后退出库主窗口。若提前退出库主程序、服务中断或收尾进程被强制终止，请在任务结束后核对有效会话，必要时按会话编号撤销。

需要重复登录时，库主可另选「签发登录文件…」。文件保存在 Vault 外的本机私有目录。点「登录其他账号…」只能使用同一库、同一世代的有效成员凭证。关窗或切换账号后文件仍有效，库主可在项目授权面板按会话编号撤销。请妥善保管文件。头像菜单的「启动时选择账号」默认关闭，按设备和库保存。同一系统账号下可直接选择本机库主，离开时仍需锁屏。

**确认前不会写入工作区。** 审阅期间如果工作区有其他提交，请刷新授权列表，重新核对。提交后没有收到回执时先刷新，或通过 `mcbtodo grants` 和 `mcbtodo audit` 查看实际结果。失去读取权限的会话不再接收更新。所有者恢复授权后可按 F5 重新核对。已关闭的会话需重新签发。

### 桌面后台工作

Linux 桌面协作版从工作详情单独确认后台执行。每批 1 至 8 项，由指派账号在工作归属范围发起。每项有独立的工作进程、运行编号和计划快照。并行执行允许时间重叠。Codex 和 OpenCode 使用各自的默认服务，后台每轮最长 6 小时。配置好的通用 ACP、CLI、Pi、纯文本和逐行 JSON 程序也能接收指派。[独立终端](agent-programs.md#直接打开原生终端)只供本人操作。发送内容包括当前工作摘要、本次要求和明确选择的技能。请先核对每个接收程序和服务，执行结果会写入共享工作。后台不带会话历史，不启用工具、计划写入或可信根目录。会话中的 CLI 需要另行授权。

后台进程持有本机运行锁并核对账号、范围、授权和运行状态。已收到的结果先写本机再提交。关闭桌面后可继续执行。机器重启、会话撤销、模型离线或进程被终止时不能保证交付。遇到未知结果先核对工作详情，按提示补记或登记中断。程序不会自动再次调用模型。

### 限制本机 Agent

「能力与权限」中的四个开关只限制当前 User 在这台设备、这个工作区世代、这个范围内的所有 Scope Shell 对话。CLI、TUI 和桌面共用，重启后保留。其他范围独立。恢复工作区产生新世代时，重新核对本机限制。开关默认不额外设限，使用时仍需具备范围权限并满足对应接入条件。打开开关不会获得新的工作区授权。 这些开关控制工作台交给程序的材料与操作。本人选择本机项目时，Agent 还可通过账号原有权限访问文件，开关不能替代系统权限。

在 `mcbtodo shell` 输入 `/agent-access` 查看本机开关。下表中的 `off` 改为 `on` 可解除这项本机限制。

| 输入 | 关闭后的效果 |
|---|---|
| `/agent-access send off` | 停止向程序发送问题，仍可本机记录并按权限处理工作 |
| `/agent-access focus off` | 拒绝附加工作。OpenCode、Codex 和通用 ACP 另用独立上下文，不续发原对话中的旧附件。重开后原生连接可续接原对话 |
| `/agent-access draft off` | 保留建议文字，不把 Agent 提出的改动保存成共享草稿 |
| `/agent-access tools off` | 关闭原生客户端的命令工具请求。先前待批准的请求不能通过重新打开开关恢复 |

改变本机限制可能中止正在进行的请求，包括桌面后台执行。已发出的内容、服务保留的历史和执行完的命令无法追回。此处不管理独立接入的 MCP、工作流作业或自定义程序自行发起的网络请求。

## 两种 Agent 接入方式

**用当前 User 征求建议**。在 Linux 运行 `mcbtodo agents` 查看本机程序，`mcbtodo agents --templates` 查看可选配置。可用 `/agent 名称` 选择接收方，也可在 TUI 会话按 F2 打开独立终端。详见[通用 ACP、CLI、自制程序和原生终端](agent-programs.md)。

**独立行动**。给 Agent 分配独立 User，并将 `MCB_SESSION` 指向为它签发的票据。验证 `mcbtodo whoami` 或 MCP 的 `daily_whoami`。可以从 `MCB_SESSION="$HOME/peer" mcbtodo mcp serve` 开始，开放读取和创建草稿。`--allow-plan-decisions` 额外开放决策工具，`--allow-work-changes` 开放直接工作提交。工具范围与工作区的有效授权需要同时满足。举例来说，只持有 `read,decide` 的 Agent 可以采纳他人计划，不能自行直接修改工作。具体工具见 [MCP 手册](mcp-daily.md)。 如只希望对方报告一项工作的结果，改用[单项 MCP](mcp-daily.md#allow-run)，由可信宿主持有读写票据，只提供工具流。

### 连接 OpenCode 和 Codex

**本人直接使用本机项目。** Linux Desktop 本机所有者在会话按 `Ctrl+L` 选程序和项目。核对工作目录与附加材料，按程序当前权限运行。完整步骤和资料问答边界见[本机项目](agent-programs.md#以本人身份在项目里提问)。下面的连接、沙箱和目录共享说明针对受限模式。

**使用受限连接**。按 `Ctrl+,` 打开「设置 → 模型与连接」，或在未连接的会话里点输入框下方的「选择模型」。选择 OpenCode 或 Codex。先核对服务和模型，再点「使用 OpenCode」或「使用 Codex」。选择连接不会发送输入框里的内容。切回「本机记录」后，普通文字留在本机。

| 连接方式 | 适用场景 | 使用前的准备 |
| --- | --- | --- |
| 已有配置 | 工作区所有者使用已设置的客户端对话、起草计划，命令工具关闭 | 在原程序登录或设置默认模型，回到「模型与连接」点「重新检测」。核对服务地址，发送问题和附件可能联网计费 |
| 本机服务 | 使用独立的模型服务和逐次工具审批 | 启动自己信任的服务，输入 `http://127.0.0.1:端口/v1` 或 `http://[::1]:端口/v1`，点「测试连接」或手动填写模型 ID。无需个人密钥 |

如果只想提问，直接输入并发送。要调整一项工作，选中它，点「附上工作」，输入“请把这项工作的截止日改到明天”。本轮会附上标题、截止日、时段、就绪状态、工作台日期和时区。工作附件不含整库、说明或票据。另行开启[可信根目录](#让原生-agent-读取可信-vault-的规则和技能)时，模型还可能读取库中的普通文件。收到计划时点「查看这份计划的差异」，核对后再提交。重启后仍可从这条回复进入同一份计划。

在受限连接中可以点输入框旁的模型名或按 `Ctrl+Shift+M`。本机服务从 `/models` 返回候选，已有配置只在设备上查找候选。搜索不发送草稿。通过此菜单切换只影响当前会话，不覆盖设备默认模型。没有候选时，可从「连接设置」检查服务或手动填写本机模型 ID。

**每个模型在这条对话里可能记得以前分享的内容。** 按 Ctrl+N 新建对话可隔开上下文。切换模型或程序不会把先前对话转交给新模型。重启后保留历史回复和已确认的模型 ID，默认回到本机记录。选择的连接方式只保存在本机，按工作区世代、User 和程序区分。原程序的模型或服务改变后，需要重新选择。

[SDK 的会话分支](client-sdk.md#保留原讨论另试一版字幕)会保留原讨论，另建一份供人阅读的文字记录。新会话需重新选择程序。工作、附件、工具授权和原生程序的上下文均须单独核对。需要给接收方补充前文时，请本人选择并检查摘录。

同一设备、工作区世代和用户可跨范围复用本机服务。Codex、OpenCode 和 [Pi、OMP](#pi纯文本和逐行-json-程序) 可共用同一个地址。每个程序最多绑定 8 个服务，模型和默认选择分别保存。第一次为另一个程序使用已有地址时，选中该条目，核对地址后填入该程序要用的模型。更改共享名称或地址前核对所有受影响的程序，地址变化后重新选择连接。解除一个程序的绑定会保留其他绑定。

新版先读取 `~/.config/mcbtodo/model-services-*.json`。尚无共享配置时，会读取 `~/.mcbtodo/state/services-*.json` 中 Codex 和 OpenCode 的旧目录，合并相同地址。首次保存才写入新配置，原文件保留。若旧文件无法解析，先检查内容和权限。不要删除原文件或把密钥填入服务地址。参阅[桌面设置](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#打开桌面设置)。

#### 找不到程序或模型时

- Linux 受限连接需要支持用户命名空间并安装 bubblewrap 和所选客户端。默认探测 `/usr/bin/bwrap`、`/usr/bin/opencode`、`/usr/bin/codex`。本机验证过 OpenCode 2.6.4 的 ACP 和 Codex 0.179 的 app-server。已有配置只交给系统安装的对应程序。
- Codex 读取 `~/.codex/config.toml` 的默认模型。官方连接还会列出 `~/.codex/models_cache.json` 中可见的模型。官方服务使用 `~/.codex/auth.json` 中的 OpenAI API 密钥或现有 ChatGPT 访问令牌。到期后先在 Codex 重新登录。自定义服务仅接受无需凭据的本机 Responses 地址。独立 profile 不会自动展开。
- OpenCode 读取 `~/.config/opencode/opencode.json` 或 `opencode.jsonc` 的标准 JSON 内容。可在原程序指定默认模型。桌面设置页同时列出其他兼容模型。若未指定默认值且有多个候选，需要先选中一项。支持兼容 Chat Completions 的内置适配器、本机地址或 `https://服务域名/v1`，可使用该服务配置中的密钥。未另设提供商的 `openai/模型名` 使用 OpenCode 凭据库内唯一启用的 OpenAI API 密钥。暂不读取 OAuth 刷新令牌、插件或密钥占位符。
- 登录文件和含密钥的配置应仅当前系统用户可读写。mcbtodo 只在发送时为原生进程提供所需凭据，不把个人目录挂给它。找到配置、列出模型都不保证服务可用。独立本机服务应支持流式输出、工具和多条系统消息，OpenCode 需要 Chat Completions，Codex 需要 Responses。

#### 在终端切换

在 `mcbtodo shell` 中，`/agent opencode` 或 `/agent codex` 使用这台设备上该用户保存的默认项，未设置时读取下方配置。`/agent local` 回到本机记录。以下命令中的 opencode 也可换为 codex。

| 选择 | 效果 |
| --- | --- |
| `/agent opencode --existing` | 使用并记住原程序的默认模型 |
| `/agent opencode --existing 模型标签` | 此次使用指定的已有配置 |
| `/agent opencode --save-existing 模型标签` | 同时将指定的已有配置设为本机默认 |
| `/agent opencode --once http://127.0.0.1:1234/v1 模型ID` | 临时使用回环服务 |
| `/agent opencode --local` | 清除该程序的默认选择，使用下方配置，保留具名服务目录 |

终端也可直接配置 `~/.config/mcbtodo/shell-agents.toml`，目录权限 0700，文件 0600。把示例模型名和端口换成实际值。原生程序路径须在 `/usr` 下，启动参数由 mcbtodo 管理，默认每轮 240 秒。用 `timeout_ms` 调整，最大 600000 毫秒。

```toml
[agents.opencode]
program = "/usr/bin/opencode"
model = "qwen-local"
endpoint = "http://127.0.0.1:1234/v1"

[agents.codex]
program = "/usr/bin/codex"
model = "qwen-local"
endpoint = "http://127.0.0.1:1234/v1"
```

在 `mcbtodo shell` 里依次输入 `/agent opencode`、`/focus 整理周会纪要` 和 `/ask --focus 请把截止日改到明天`。用 `/plan UUID` 选取指定计划，`/review` 核对，`/confirm` 确认。TUI 会话按 F2 切换程序。两个终端入口都用 `/ask` 明确发送。

### 本轮只附加选中的技能

在 Linux 桌面端，打开会话或后台执行确认页，查看技能正文，勾选本次要用的条目，再核对程序和发送范围。默认不附加。只用技能时，保持 Vault 文件和 CLI 授权关闭即可。是否同时附上当前工作由会话中的工作附件选项单独控制。后台任务总会附上所选工作的摘要。

例如把每日复盘、依赖检查、收件箱整理、改期和周计划分别放在以下文件中。其他技能也可以使用同一目录结构，文件名区分大小写。

```text
.agents/skills/mcbtodo-daily-review/SKILL.md
.agents/skills/mcbtodo-dependencies/SKILL.md
.agents/skills/mcbtodo-inbox/SKILL.md
.agents/skills/mcbtodo-replan/SKILL.md
.agents/skills/mcbtodo-weekly-plan/SKILL.md
```

- 仅本机库主可从当前 Vault 选择技能。所在范围需允许外发和附加工作，项目范围也可使用。具名成员不能通过技能选择器读取库主文件。
- 技能作为参考材料置于本轮问题前，示例不代表当前库的事实。只传所选目录名与 `SKILL.md` 全文。附件本身不提供其他文件、工具权限、CLI 或脚本执行能力。已单独信任根目录时，Codex 和 OpenCode 的普通会话仍能读取下文所述的整个只读副本。要严格限定文件范围，请先关闭根目录信任。
- 技能目录名由 1 至 96 个 ASCII 字母、数字、短横线或下划线组成。只接受 UTF-8 普通文件，拒绝文件链接、跨挂载路径和部分常见凭据格式。每份最多 64 KiB，发现的技能正文合计最多 1 MiB。每次最多选 32 份，问题、工作附件与技能合计按编码后 64 KiB 限制。请事先审核正文，移除密钥、票据和不宜发送的信息。
- 程序在发送前重新核对指定文件、工作区身份、范围与授权。内容变化后须重选。下一轮不自动附加。原生客户端按技能选择和内容隔离会话上下文，重新选用相同技能时可能续接对应历史。模型回复可能引用正文，后台结果可被工作读者看到。
- SDK 通过 `Desk::agent_programs()` 枚举本机程序，通过 `Desk::vault_skills()` 获取本地预览。会话用 `Desk::ask_with_skills(prompt, focus, &selected)` 发送已核对的条目，仍走原会话的记录、取消和审批逻辑。后台对每个 `Desk::prepare_background(item)` 返回的任务单独调用 `job.set_skills(&selected)`，再用 `Desk::start_background(&jobs)` 提交。空列表表示本次不附技能。

### 让原生 Agent 读取可信 Vault 的规则和技能

这里配置受限连接看到的只读副本。本机项目模式直接使用你选的目录，能读写哪些文件取决于系统和 Agent 的授权。

Linux 上的 Codex 和 OpenCode 默认在独立的 `/work` 中启动。切换 Scope 或从 Vault 目录启动客户端，都不会让 Agent 自动读取根目录。需要项目技能时，先在已经建好的库中放置普通文件，例如 `AGENTS.md` 和 `.agents/skills/mcbtodo-replan/SKILL.md`。两者都在根目录下，保留 `.mcb/` 给 mcbtodo 管理。

在当前源码构建的 Shell、TUI 或链接了对应 SDK 的桌面会话里，切到根范围后输入下列命令。命令本身不调用模型。已发行的核心 0.8.0 和 Desktop 0.9.0 不含此选项。只替换后台服务无法更新桌面里的 SDK。

| 输入 | 作用 |
| --- | --- |
| `/agent-root` | 查看当前模式并核对实际目录。 |
| `/agent-root trust` | 允许本机所有者的根范围原生会话读取该库。先核对目录里的文件和模型服务。 |
| `/agent-root off` | 撤销信任，后续请求回到独立目录。已发出的内容无法收回。 |

**信任整个可见文件集。** 每轮从核验过的根目录制作临时只读副本，作为原生程序的 `/work`。普通文件和 `.agents/skills/` 可见。其他隐藏路径（包括 `.mcb`、`.codex` 和 `.opencode`）、`node_modules`、`opencode.json` 和 `opencode.jsonc` 不进入副本。可见路径中有符号链接、硬链接、跨挂载、特殊文件或识别到的会话票据时停止启动。每轮最多复制 4,096 个文件与目录、32 层目录、64 MiB 文件内容。请把凭据和不宜提供给模型的材料放在库外。

规则和技能信息可能随提问发往模型服务，即使没有附上工作或关闭了工具。工作附件和根目录访问分别控制。修改规则后，下一轮会重新准备文件。原生程序可能保留以往上下文，需要从头读取时另开对话。只读副本不提供数据库、工作区连接或额外写入权限。修改日程仍使用工作台、CLI 或经授权的 MCP 操作。

授权保存在本机，绑定根身份、世代、所有者、实际路径和目录身份。具名会话、子范围和自定义逐行程序不继承。其他已经打开的窗口须再次确认或重新打开。目录迁移后在原授权下先用 `/agent-root off` 清除旧位置，再核对新目录。恢复备份会生成新世代，规则文件随库恢复，信任不会随库恢复。每次重新授权都使用新的原生会话历史。切回旧客户端前先用支持这项功能的客户端关闭信任，旧客户端会拒绝含未知字段的权限设置。

### 通过原生会话访问本库

配套桌面端的「会话 → Vault 权限」可以查看、开启和撤销文件信任与 CLI。先查看目录，再分别授权。文件信任本身不会开启原生 CLI。仅本机所有者在根范围可用，需要启用工具、附带工作权限和独立本机模型服务。实际附上当前工作时，该轮 CLI 限为只读。

| 界面选项 | Shell 等价操作 | 权限 |
| --- | --- | --- |
| 查看 CLI 状态 | `/agent-cli` | 核对目录、本窗口授权、服务与需要的权限。 |
| CLI 仅查询 | `/agent-cli read` | 查询日历、复盘、收件、依赖、计划或预览日常调整。 |
| CLI 查询并申请写入 | `/agent-cli write` | 可额外申请日常变更或计划操作。每次写入前审阅当前差异并单独批准。 |
| 关闭 CLI | `/agent-cli off` | 关闭数据连接，保留原文件信任。撤销根目录信任同时关闭 CLI。 |

已授权的查询结果和文件可能随工具输出发往模型。更改级别后使用新的原生历史，其他窗口需要重新核对。授权仅在当前库、用户、范围、服务与工作版本仍匹配时有效。超过 512 字节无法完整展示的审批会被拒绝。命令通过不等于操作已提交，遇到未知回执时先读回，避免重复写入。

Linux 版需要启用 host 和 native-agent，并能找到配套核心程序。OpenCode 通过沙箱内的 mcbtodo 调用原生 CLI。Codex 使用 app-server 的 mcbtodo 动态工具，传 argv 和可选的 stdin，工具获批后在独立无网络沙箱执行原生 CLI。Codex 自身仍是只读模式。每轮临时端点绑定当前 SDK 会话，逐条校验命令、权限、范围、时区和版本，不向客户端挂载真实数据库。该入口不接受管理、备份、服务控制或任意工作区请求。

### 工具审批与中断

![OpenCode 请求执行命令，等待一次性批准](images/sqlite-approval.png)

- GUI 显示工具、参数和执行位置。核对后点「仅允许这次」或「拒绝」。TUI 按 y 或 n。CLI 用 `/allow 编号` 或 `/deny 编号`。脚本用 `mcbtodo shell --events` 读取进度快照和本次审批编号，再写回答复。普通管道遇到审批会拒绝。
- 受限连接使用已有配置时禁止命令工具。使用独立本机模型且允许工具时，OpenCode 的 shell 需要逐次审批，可信根目录模式还可逐次批准 skill。Codex 采用只读环境和受限审批策略，内部只读操作可能自动进行。mcbtodo 逐次处理客户端实际发来的审批请求。审批前再次核对当前 User 的 `tool` 权限。拒绝、撤权或工具失败时不采用本轮建议。**已执行的工具可能产生外部影响，撤回计划无法回滚这些影响。**
- 点击「停止」、按 Esc 或在 CLI 输入 `/stop`。需要继续时用 GUI 的「恢复提问」、TUI 的 Ctrl+R 或 CLI 的 `/recover` 取回问题。重新核对结果和附件后自行发送。强制退出时最后一次调用结果可能未知，先查共享计划和工具实际状态。系统不会自动重发问题、沿用批准或从半个词接着生成。
- 每个原生会话有自己的 `/home` 和 `/work`，只读挂载 `/usr`。默认不提供 Vault 文件。**仍共享主机网络。** 仅运行受信任的程序和服务，注意命令可联网。本机地址也可能由其他服务继续转发请求。

### Pi、纯文本和逐行 JSON 程序

以下配置可追加到当前系统用户的 `~/.config/mcbtodo/shell-agents.toml`。保留已有配置，同名条目只定义一次。目录权限为 0700，文件权限为 0600。按需选择其中一段。每个程序都可用于会话或后台，后台指派填写对应的配置名，例如 `pi`。

```toml
[agents.pi]
program = "/usr/bin/pi"
protocol = "pi"
endpoint = "http://127.0.0.1:1234/v1"
model = "qwen-local"
timeout_ms = 180000

[agents.omp]
program = "/usr/bin/omp"
protocol = "omp"
endpoint = "http://127.0.0.1:1234/v1"
model = "qwen-local"
timeout_ms = 180000

[agents.echo]
program = "/usr/bin/cat"
protocol = "text"
args = []
timeout_ms = 5000

[agents.summary]
program = "/usr/bin/jq"
protocol = "json"
args = ["-c", "{message: (.focus.title // .prompt)}"]
timeout_ms = 5000
```

后台执行只发送本次核对的工作摘要、交付要求和所选材料。重试默认从空会话开始。上一次由相同账号发给同一程序的结果被退回时，发起人可以单独选择把该项的原文与意见一起交给程序修订。这项选择不传播给同批其他工作。更换程序、切换账号、最近一轮被停止或已通过时不能沿用此附件。模型的说法仍需用工作记录核对。

**Pi、OMP** 使用本机兼容 Chat Completions 的服务。先把端口和模型 ID 改成服务提供的实际值。地址只接受 `http://127.0.0.1:端口/v1` 或 `http://[::1]:端口/v1`。以 Pi 为例，需要支持下列选项的系统版 `/usr/bin/pi`。mcbtodo 在临时 HOME 生成仅包含这一项服务的 `models.json`，使用 `openai-completions` 和占位密钥 `local`。服务需允许无需个人凭据的调用。程序参数由 mcbtodo 管理，请不要给 Pi 配置 `args`。

```text
--mode rpc --offline --no-session --no-tools --no-mcp
--no-extensions --no-skills --no-context-files --no-prompt-templates
--no-themes --no-approve --system-prompt <固定文字说明>
--provider mcbtodo --model <所选模型 ID>
```

`--offline` 关闭 Pi 启动时的联网发现。模型请求仍发到所选本机服务。Pi 不读取个人登录、已安装扩展、项目配置或自动发现的技能。手动选中的技能随标准输入发送。运行 `/agent pi` 后输入 `/ask 用一句话写出今天的目标` 可验证连接。

**OMP** 需要支持原生 RPC 的 `/usr/bin/omp`，由程序生成临时的 `models.yml` 和 `config.yml`，勿自定义启动参数。使用 `/agent omp` 选择。宿主按 OMP 的启动通知协商版本，核对所选模型和可用命令。系统版 Pi 与 OMP 使用不同的会话处理代码。两者在受限连接中都关闭原生工具、扩展和自动加载项目上下文。

前台支持的只读查询包括 Pi 的 `/ask /session` 和 OMP 的 `/ask /tools`、`/ask /context`。它们不请求模型。默认每轮独立启动，查询显示临时会话自身的状态。在[支持保留上下文的客户端](client-sdk.md#对接原生会话)主动开启后，同一连接能在内存中保留多轮文字。用户身份、范围、授权、服务或程序变化时，需要重新核对连接。

**纯文本** 使用 `/agent echo`，再输入 `/ask 你好`，应收到原文。换成其他 CLI 时，选择支持非交互运行、标准输入读到 EOF、标准输出只写 UTF-8 回答、退出码为零表示成功的程序。可在 `args` 数组中填写各个固定参数，程序按原样逐个接收，不经过 shell 展开。问题和附件均通过标准输入传入。附带工作时额外提供工作摘要 JSON。文本输出可按片段显示，形似命令、JSON 修改或工具事件的文字只作为回答。程序若一次性输出，则结束前可能没有预览。

**逐行 JSON** 使用 `/agent summary` 后输入 `/ask 示例`，应收到“示例”。使用 `/ask --focus 示例` 会返回工作标题。这个示例需要系统安装 `jq`。两个演示程序均不调用模型。省略 `protocol` 时，自定义程序默认使用逐行 JSON。Codex 和 OpenCode 使用固定的原生协议。

**隔离和限制**。Pi、OMP、纯文本、所有后台程序，以及带所选技能的 JSON 程序在 Linux bubblewrap 中运行。每次启动使用空的 `/work`，临时 `/home` 和 `/tmp`，只读 `/usr`。自定义程序在 `/usr` 外时只额外挂入该可执行文件，依赖宿主目录、其他脚本或用户配置的程序需要调整。原有不带技能的 JSON 会话仍按下文采用清空环境和临时工作目录的受信任程序模式。只接入可信程序，避免在参数里填写任何秘密。沙箱共享宿主网络。本地服务可以转发请求。

Pi、OMP 和纯文本每轮默认 240 秒，JSON 默认 5 秒，可用 `timeout_ms` 配置 1 至 600000 毫秒。纯文本与逐行 JSON 的标准输出总计最多 64 KiB。Pi 和 OMP 单独核对 RPC 帧、整轮流量及最终正文的长度。超时、用户取消、撤权、输出无效或非零退出均不采纳结果。后台只接收文字成果，拒绝修改建议和工具报告。确认成功后转为待复核，失败或主动停止不进入复核。

### 自定义逐行接入程序

上面的[纯 Rust 示例](../crates/client/examples/scope_due.rs)读取工作台日期，生成建议。可以把程序替换成接入模型的适配器，或配置多个名字。文件在设备的 `~/.config/mcbtodo/shell-agents.toml`，目录权限 0700，文件 0600。仅配置本机信任的程序。

```toml
[agents.due]
program = "/absolute/path/to/scope_due"
args = []
timeout_ms = 5000
```

1. `/agent` 列出程序，`/agent due` 选择。名字为 1 至 32 个 ASCII 字母、数字、下划线或短横线，`local` 保留。配置变化后须重新选择。`mcbtodo shell` 的普通文字留在客户端。`/ask 帮助` 只发送 `{"prompt":"帮助"}`。
2. `/focus 校对报告` 后输入 `/ask --focus 明天截止`。同名工作应指定 UUID。输入额外包含 `date`、`timezone` 及 `focus` 的标题、截止日、时间块和就绪状态。程序收不到完整工作台、会话票据、继承的环境变量或对话历史。发送前后都校验当前身份和可读性，分享焦点时还核对工作区游标。等待期间撤权或版本变化时，过期回复不会成为草稿。
3. 标准输入为一个 JSON 对象。标准输出支持单个结果或下文的逐行事件。回复可为 `{"message":"已核对"}` 或 `{"message":"建议明天截止","edits":[{"action":"due","date":"2026-12-20"}]}`。仅 `--focus` 接受编辑，最多三项。另支持 `{"action":"edit","title":"新标题"}`、`{"action":"clear"}` 清除截止日、`{"action":"schedule","start":"2026-12-19T09:00","end":"10:00"}`。移动已有时段可传 `{"action":"schedule","start":"2027-01-05T15:00","end":"16:00","replace":{"start":"2027-01-05T13:00:00Z","end":"2027-01-05T14:00:00Z"}}`，移除则传 `{"action":"unschedule","remove":{"start":"2027-01-05T13:00:00Z","end":"2027-01-05T14:00:00Z"}}`。有多个原时段时必须用 `replace` 或 `remove` 完整照抄附件中 `focus.block` 或 `focus.extra_blocks` 中的一个时段。原段缺失、已变或不存在时整组建议不生效。只有一个原段时可省略。目标由工作台绑定，拒绝指向其他对象。回复文字中的命令不会执行。非空修改保存为一份新草稿，申请者仍需 `draft`。
4. 配置、发出和接收的内容各上限 64 KiB，单条会话输入最多 4096 字节。`timeout_ms` 为 1 到 600000 毫秒，默认 5000。Linux 每轮直接启动一个进程，使用空临时目录，按进程组清理。慢程序会占用发起调用的时间。不管理常驻模型进程，也不在设备间同步对话。

## 本机对话和流式回复

GUI 和 TUI 在当前范围按 `Ctrl+N` 新建对话。也可用 `/chat-new 评审`、`/chat-title 收尾`、`/sessions` 和 `/switch 2`。编号按最近使用排序，脚本请使用对话 UUID。这里的对话与赋予访问资格的具名会话相互独立。切换对话不会变更主体或授予权限。

已完成的轮次保存在本机 `~/.mcbtodo/state/`，按根身份、世代、User、Scope 隔离。每条对话保留最近 100 条消息，每个隔离文件上限 16 MiB。文件损坏或超限时保留原件并提示。具名用户的 `/notes` 回复不写入记录。对话可能含工作标题和程序返回的文字，请保护本机账户。未发输入留在窗口。原生调用发送前保存问题和待核对状态。同一对话同时只允许一个窗口发送，其他窗口可查看已保存的结果。重启后恢复为 local，重新选用同一程序、地址和模型即可连接原会话。原生程序另存自己的历史，可能长于界面保留的 100 条。工作区备份不包含这些本机记录。

使用自定义逐行程序时，选定一项工作，选择 `/agent due`，发送 `/ask --focus check`。适配器逐行输出 JSON，每一行及时刷新。下面是一轮只读比较的例子。

```jsonl
{"delta":"正在核对截止日期。"}
{"tool":{"id":"due","name":"compare_due","status":"running","detail":"读取随请求提供的日期"}}
{"tool":{"id":"due","name":"compare_due","status":"completed","detail":"尚未设置截止日"}}
{"message":"可以补充截止日期。"}
```

一轮最多 64 个工具。每个 ID 先报告 running，再以相同名称报告 completed 或 failed。允许多项交错。最后一行是普通结果对象，文字追加到已有片段。片段已完整时可用 `{}` 收尾。缺少终态、超限、超时或无效帧都会中止，不生成草稿。工具事件只代表接入程序的报告，客户端不会据此执行命令。整个回复结束后才核对权限和焦点版本，再处理编辑建议。

## 设备、恢复与信任范围

具名票据保存在 Vault 外的私有文件，工作区只保留校验值和会话状态。票据先写盘再登记，已有文件不会被覆盖。若登记出错或答复丢失，文件可能已经存在。先用 `mcbtodo session list` 核对，必要时按会话 ID 关闭。授权命令丢失答复时查 `mcbtodo grants` 与审计，重新运行命令可能签发第二条独立路径。

票据绑定根、世代、会话和范围。保留原票据可以在同根同世代重启后继续。替换文件不会改变已连接客户端的身份，换 User 请重连。无效票据、服务离线或会话关闭会导致具名请求失败。创世管理者使用本机 Daemon 每次启动更新的凭据。[交接根管理权](scope-authorization.md)后，每位管理者使用自己的有效管理票据。本机凭据只代表仍有管理权且明确绑定的用户。所有具名客户端都需要在线服务。

**目前适用于同一设备上相互信任的程序。** 能直接访问本机所有者文件或数据库的程序，也能绕过具名入口。清空环境变量不能隔离同一系统账户的文件和网络访问。不要将不受信任的程序作为本机输入程序。同机其他系统账号和其他设备可以使用[工作区 TLS 会话](scope-authorization.md#同机跨账号与跨设备)。该入口不提供凭据同步或本机恶意程序隔离。

## 如何复验

```sh
cargo xtask smoke shell
cargo xtask smoke native
cargo xtask bench scope-shell --authority --samples 12
cargo run --locked --release -p mcbtodo-xtask -- bench scope-shell --samples 32
```

`smoke native` 在临时 HOME 启动真实的 Codex、OpenCode 和工作区服务，模型端由 Rust 程序在本机回放固定响应。合成配置覆盖跨用户拒绝、重启恢复、服务变更拦截和测试密钥落盘检查，不使用个人登录。独立本机模式覆盖工具批准、拒绝、撤权、中断、强制退出、换程序、恢复对话、委托起草、采纳和撤回。实际模型的质量和服务兼容性需要另验。

可用 `TMPDIR` 选择一个可写的短路径，便于在不同卷上复验。使用 Unix 域套接字，过长路径会失败。`smoke shell` 创建一次性 HOME，启动真实 CLI、Daemon 和 MCP 进程，用 Rust 测试程序检查输入与撤权。TUI 和 GUI 单独用 `cargo xtask smoke tui`、[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行) 验证。SQLite 测试另行在撤权 COMMIT 前后终止子进程，检查重启后的授权链。

当前开发树以 Linux 为目标，依赖本机文件锁、私有权限、Unix 域套接字、SQLite WAL 和同步写入。Vault 与基准都不要求 Btrfs。2026-12-19 在 Linux aarch64 本地卷、临时 ext4 虚拟磁盘及内核 `ntfs3` 挂载的 NTFS 虚拟磁盘上，`smoke shell` 均通过。虚拟机里以普通用户运行，NTFS 测了指定 uid、gid 以及另加 `dmask=0077,fmask=0177` 两种挂载。这里只验证功能，未模拟硬件掉电，未验证 NTFS-3G、网络盘或 Windows 原生运行。

### 局部计算和延迟

按主体和目标 Scope 索引直接授权，主体可以是个人或团队。核对有效性只沿候选授权回溯父链。撤权写入一个事实，后代无需批量重写。代价随本主体在该范围的候选数量、授权深度和索引查找变化。启动时从持久事实重建索引。退出团队时扫描授权并永久撤销该成员经本组签出的直接委托。列出全部授权、跨范围汇总和部分计划检查仍可能随数据规模增长。焦点请求仍使用整个根的游标，无关修改也可能使建议需要重试。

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
