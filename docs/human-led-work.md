# 把工作交给 Agent，自己决定何时完成

准备发一份活动通知。场地确认单写着「19:30 开始」，通知草稿写的是「19:00 开始」。你想请 Agent 找出差异、建议何时校对，但要自己核对原件、改稿、决定何时发布。

在 mcbtodo 里建两项工作，让「发布通知」依赖「核对活动时间」。这样，即使助手说“已处理”，你仍能看到发布在等哪一步。**先看原件和修订稿，确认无误后再完成核对。** 解锁发布只意味着这项工作可以开始。

想先试一遍，可以[在临时工作区演练交接](#在终端演练一次交接)。已有成员账号、要交回执行记录时，直接看[单项委派与复核](#需要登记执行时怎样只交一项工作)。

## 先把要求说清楚

只需要校对意见时，给助手一段可以分享的文字就够了。下面的委托可直接复制到任意会话，也可以交给同事。无需安装技能、连接工作区或交出账号。

> 请校对这两句。场地确认单为「19:30 开始」，通知草稿为「19:00 开始」。列出不一致的原文，给出一句修订建议。只读这两句，不改文件、不发送通知、不完成工作。如果不能判断哪份材料有效，说明需要我核对什么。

一份可验收的回复会指出两个时间相差 30 分钟，建议把草稿改成「19:30 开始」，并提醒你核对确认单是否为最新版本。若只收到“已检查”，要求补交原句和改动依据。换一位助手时，交给它同一项工作的编号、已核实的事实和剩余问题即可。

需要助手进入项目时，再选合适的入口。

| 需要做什么 | 你要决定什么 |
| --- | --- |
| 在本机项目里工作 | 在支持本机程序的 Linux [桌面会话](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#在独立会话里继续工作)中，以本机所有者身份点「在本机项目中使用 Agent…」。核对程序和项目目录，选好后再决定要发送什么 |
| 让助手单独查看或起草 | 在[指定范围](scope-authorization.md)给独立用户发会话。只看工作给 `read`，需要保存计划才加 `draft`。把 `decide` 和 `write` 留给负责决定和提交的人 |
| 登记分工和复核 | 在启用团队功能的桌面端，从工作详情的「分工」指派执行者与复核人。填 Agent 名称只登记标签，不会启动程序或授予权限。成员账号执行和复核另需写权，[执行记录](workspace-root.md#指派与实际执行)与工作完成分开保存 |

从[终端工作台](tui-daily.md#指派执行和复核)也能接管。在工作台按 F8 选择工作，按 `A` 查看分工，用 `R` 登记执行或复核。按 `T` 进入任务中心，核对工作和运行编号。

### 在桌面上把哪些内容交给程序

**请助手在项目里工作**

1. 先选工作，按 `Ctrl+L` 进入会话。用 `Ctrl+Shift+O` 选择程序和本机项目，点「核对项目」，检查可执行文件与目录，再点「使用此项目」。选择本身不会发送问题。
2. 按需点「附上工作」，用 `@` 或加号「添加本轮上下文」选取可以分享的资料或收件，用「技能」选择本轮说明。点开每一项核对内容，确认接收方后手动发送。材料有更新、更换接收方或重新选择同一项目时，先重新核对，再按需重选。

Agent 使用你的本机工作环境，可能读写文件、联网。它自身的权限与审批仍生效。附件列表不能限制它在系统里的全部操作。

**只就一份正文提问**

资料页的 `Q` 和「私人摘录」里的「预览一次性提问」不使用工具，也不写入工作台会话。如果当前选了本机项目，先回到会话，点项目路径并选「改用受限连接…」。在打开的设置里核对连接与模型，点「使用 Codex」或「使用 OpenCode」。确认会话显示「受限模式」后再回到原页面，核对正文、接收方和问题。正文仍可能发往外部服务。

换一个程序继续使用同一账号，工作区仍可能把操作记在你名下。需要独立归责时，先核实助手实际使用的身份。对话中不要粘贴会话票据、密钥或未获准分享的原件。

## 在终端演练一次交接

在 Linux 上[安装核心](../distro/README.md)，确认 PATH 里有 mcbtodo 0.12.0、Bash 和 jq。你将分别扮演自己和校对助手，使用真实的工作区服务、两种身份和一份共享计划。练习不会调用模型、发送通知或启动桌面。日期固定，便于核对。

### 1. 只把练习数据放进新目录

在终端先运行这一段。记下打印的目录，在新打开的 Bash 中依次执行后面的代码块。若创建目录或启动 Bash 失败，停在这里。

```bash
demo=$(mktemp -d) && printf '%s\n' "$demo" &&
  env -i HOME="$demo" XDG_CONFIG_HOME="$demo/config" PATH="$PATH" \
    GUIDE_HOME="$demo" bash --noprofile --norc
```

下面的临时 HOME 只用于保护日常数据。平时在已有项目里工作，直接选用自己的工作区。运行中若报错，先核对原因，别把剩余命令粘回原终端。

```bash
set -euo pipefail
umask 077
cd "$GUIDE_HOME"
test "$PWD" = "$HOME"
mcbtodo --build-info | jq -e 'select(.version == "0.12.0" and .workspace_ipc == 13)'
mcbtodo workspace init 演练
mcbtodo serve >service.log 2>&1 &
service=$!
trap 'kill "$service" 2>/dev/null || true; wait "$service" 2>/dev/null || true' EXIT
for n in {1..100}; do
  if mcbtodo shell </dev/null >/dev/null 2>&1; then break; fi
  sleep 0.05
done
mcbtodo shell </dev/null
set +e
scope=$(mcbtodo workspace scope 活动通知 | jq -er '.created[0]')
owner() { mcbtodo --scope "$scope" "$@"; }
check=$(owner add 核对活动时间 --ids)
send=$(owner add 发布通知 --after "$check" --ids)
printf '核对 %s\n发布 %s\n' "$check" "$send"
owner whoami
owner why "$send"
```

`owner` 在「活动通知」范围内以你的身份执行命令。`whoami` 中的 `cursor.root` 和 `cursor.epoch` 标明工作区及其世代，`scope` 标明范围。`why` 应列出阻塞发布的工作编号 `$check`。若服务未就绪，查看练习目录的 `service.log`。建库和启动检查通过后，Bash 遇到命令失败会保留现场。遇到报错请停下，按文末的恢复步骤核对。

### 2. 让助手只提建议

这次允许助手给两项工作建议截止日期。为它创建单独的用户和会话。下面的 `helper` 只在调用时选用这张票据，不会切换你的默认账号。

```bash
assistant=$(mcbtodo user add 校对助手 | jq -er .id)
grant=$(owner grant "$assistant" --rights read,draft | jq -er .id)
session=$(owner session open "$assistant" --out "$HOME/reader" | jq -er .id)
helper() { MCB_SESSION="$HOME/reader" mcbtodo "$@"; }
helper whoami
helper next
helper why "$send"
```

核对两个身份的根、世代、范围相同，用户不同。助手的 `rights` 应只有 `read` 和 `draft`。`next` 列出核对工作，发布仍受阻。这里由你在同一个系统账号下模拟两种身份，不能靠这个函数限制同一系统账号能访问的文件。

```bash
plan=$(helper plan draft --due "$check" 2030-05-07 --due "$send" 2030-05-08 --ids)
printf '计划 %s\n' "$plan"
owner show "$check" --json | jq '.rows[0].item | {id, title, due}'
```

助手交回计划编号，校对意见通过原对话另交。此计划只保存两项截止日建议。草稿已保存，核对工作的 `due` 仍为 `null`。起草计划不会替你修改通知。

### 3. 收回权限，保留草稿

确认助手没有待核对的写入后，撤回这次授权，再关闭它的会话。

```bash
mcbtodo revoke "$grant"
helper whoami
mcbtodo session close "$session"
draft=$(owner plan show "$plan" --json)
jq . <<<"$draft"
```

本例中助手只拿到一份授权，撤回后应看到 `rights` 变成空数组。实际项目还要核对团队和其他授权路径。关闭一张票据只结束对应会话。你仍能读到两行草稿。

### 4. 只接受有依据的那一行

核对两行的 `id`、标题、原值和新值。第一行是 5 月 7 日前核对时间，第二行建议 5 月 8 日发布。发布日还没定，先只选第一行。若顺序或工作编号不符，先停下。

```bash
owner plan revise "$plan" --only 1 --proof "$(jq -er .proof <<<"$draft")"
reviewed=$(owner plan show "$plan" --json)
jq . <<<"$reviewed"
```

现在第一行的 `selected` 应为 `true`，第二行为 `false`。检查 `issues` 和 `conflicts`，本例都应为空。可以停在预览，不采纳这份计划。确认采纳第一行后才运行下一段。使用刚才看过的 `proof`，让服务核对你审阅的版本。

```bash
owner plan apply "$plan" --proof "$(jq -er .proof <<<"$reviewed")"
owner show "$check" --json | jq '.rows[0].item | {title, due, status}'
owner show "$send" --json | jq '.rows[0] | {due: .item.due, blocked_by}'
```

核对工作的截止日应为 `2030-05-07`，状态仍为 `todo`。发布没有截止日，仍在等核对。

### 5. 用原件验收，单独完成工作

对照最新版确认单，把通知改为「19:30 开始」，再读一遍。练习中可用下面两行文字模拟这一步。真实工作要打开实际交付物，不能只看助手给出的摘要。

```bash
printf '%s\n' '确认单：19:30 开始' '修订稿：19:30 开始'
owner workspace done "$check" --prepare >finish.json
jq . finish.json
request=$(jq -er .request_id finish.json)
```

`--prepare` 只生成请求。请求没有记录你登录的账号和所选范围。再次用 `owner whoami` 核对身份、会话、范围和当前游标，确认根、世代和版本与 `base` 一致，唯一动作是 `done`，`items` 中只有核对工作的编号。确认后提交一次。

```bash
owner workspace apply <finish.json
```

保留原请求。下面只查询已有结果，不会再次提交。

```bash
owner workspace receipt "$request" | jq '{request_id, commit, completed, unlocked}'
```

`completed` 应只有 `$check`，`unlocked` 应只有 `$send`。核对无误后，查看下一步。

```bash
owner next
```

此时「发布通知」才出现在下一步中。由你决定是否发布。

在练习 Bash 中执行 `exit`，退出时会停止本次服务。临时目录保留了演练数据和已关闭的票据，核对路径后可自行删除该目录。

## 需要登记执行时，怎样只交一项工作

假设你希望在任务里看见谁接手了校对、何时交稿、被退回过几次。这时可用 [MCP 单项执行](mcp-daily.md#allow-run)。只想得到修改建议时，用开头的委托即可。

### 先由人指定执行者

这是另一条路径。**不要给上面练习中的助手追加写权。** 这里需要已经有归属范围 `read,write` 授权的普通成员账号，使用独立的非管理会话。单项限制只适用于本次 MCP 连接。原票据在其他客户端仍有一般读写权。让可信宿主保管票据，只把工具流交给执行者。同一系统账号下，其他程序仍可能访问本机文件和终端。没有合适的宿主时，请让对方用文字交回证据。

下面只演示本机连接。若使用[跨设备会话](scope-authorization.md#同机跨账号与跨设备)，不要照抄本机的 `--vault`。每次调用都用对应角色的原 TLS 票据设置 `MCB_SESSION`，并带 `--require-remote` 和 `--scope "$SCOPE"`，包括查询回执。仍需用 `whoami` 确认连到了预期的工作区和身份。

在 Linux 的管理终端中，先设置已有 SQLite 目录 `ROOT`、归属范围 UUID `SCOPE`、工作 UUID `WORK` 和成员账号 UUID `MEMBER`。使用已连接本机服务的负责人身份。先确认这是要交办的那一项，核对原分工、前置和未结的运行。任一步报错就停下，保管好预览目录。

```sh
umask 077
review_dir=$(mktemp -d)
project_work() { mcbtodo --vault "${ROOT:?}" --scope "${SCOPE:?}" "$@"; }
mcbtodo --build-info
project_work whoami
project_work show "$WORK" --json
```

确认要替换整份分工后，生成预览。下面的命令让指定成员执行，由实际提交指派的人复核，不保留旧旁观者。指派不会自动授权或启动程序。

```sh
project_work --prepare workspace assign "$WORK" "$MEMBER" >"${review_dir:?}/assign.json"
jq . "${review_dir:?}/assign.json"
```

**每次提交前重新核对。** 通用请求只带 `request_id`、`base` 和 `actions`，不绑定登录账号或所选范围。重看 `whoami` 和 `show`，确认用户、会话、范围与原来相同，当前游标的根、世代、序号和摘要与 `base` 一致，工作编号、人员及动作符合原意。换票、换项目或版本有变时，停下重新审阅，不把旧预览交给新环境。确认后只提交一次。

```sh
project_work workspace apply <"${review_dir:?}/assign.json"
```

指派或下文的复核提交后若丢失答复，从对应的预览文件读取 `request_id`，设为 `REQUEST_ID`。由原提交人在同一工作区、世代、范围和原会话中执行 `project_work workspace receipt "$REQUEST_ID"`。执行者的 `run_receipt` 查不到这两类提交。结果未定时暂停，不重发。

### 从开始到交还

确认指派已保存，跳过 [MCP 手册](mcp-daily.md#allow-run)中的指派示例。由可信宿主把成员票据路径设为 `TICKET`，仅对 MCP 服务进程执行 `MCB_SESSION="$TICKET" mcbtodo --vault "$ROOT" --scope "$SCOPE" mcp serve --allow-run "$WORK"`。该连接只提供下面五个工具，不会启动外部程序。对方仍需从你这里拿到允许阅读的材料和验收要求。

1. 执行者先用 `run_status` 核对身份、范围、工作编号和就绪标志。若工作受阻，由负责人用 `project_work why "$WORK"` 查明前置。只有人已委派且 `can_start` 为真时，才用 `run_start` 登记新的一轮。收到开始回执后再做事。
2. 交稿前重新核对 `run_status` 中的 `can_finish` 和本轮 `run`。用 `run_finish` 交回允许共享的结果。成功只进入 `pending_review`。缺少依据时先停下，核实外部动作后用 `run_stop` 写明原因。登记停止不会终止外部进程。
3. 每次写入保留不同的 `request_id`，同一轮共用一个 `run`。断线时在原身份、会话、库、世代、范围和工作下，用 `run_receipt` 查原请求、运行和动作（`start`、`finish` 或 `stop`），核对工作编号、提交和状态。人已复核后，原交稿回执仍可能显示当时的待审状态。查不到、编号不符或撤权后被拒，都先交给人核实，不能重放。

### 由人复核或改派

用 `project_work show "$WORK" --json` 查看 `rows[0].item.execution.runs`，按交回的运行 UUID 定位，核对提交人、结果和实际材料。将本次待审的运行编号设为 `RUN`。如果只写了“已检查”，可以这样准备退回意见。

```sh
printf '%s' '请列出两份原文各自的时间和出处。' |
  project_work --prepare workspace run review "$WORK" "$RUN" return >"${review_dir:?}/review.json"
jq . "${review_dir:?}/review.json"
```

也可以在核实证据后把 `return` 换为 `approve` 并写出通过依据。每次只生成一个决定，另一次复核请用新文件。确认动作、运行号和反馈，重做上面的提交前核对，再提交本次决定。

```sh
project_work workspace apply <"${review_dir:?}/review.json"
project_work show "$WORK" --json
```

退回后，把缺的证据和下一步说清楚。要改派，先核实旧进程已停、执行记录已结束，确认没有未决提交，再由有写权的原指派人或管理者替换分工。复核通过后工作仍可处于待办，达到完成条件才另行完成。

通常只有启动账号可以结束本轮。若启动者在归属范围已失去全部有效写权，管理者可以[登记失败或停止](workspace-root.md#指派与实际执行)并说明原因，不能代交成功。仅关闭一张票据可能仍有其他授权。

结果和停止原因必须非空，各限 8192 个 UTF-8 字节。复核意见限 4096 字节，退回必填，通过可以留空。换行也计入，不能含 NUL 字符。超长时重新撰写并完整核对，不要截断提交。

## 中途接管或断线时

| 发生了什么 | 先做什么 |
| --- | --- |
| 助手越界或需要换人 | 停止继续派发，到实际运行程序里中止任务，核对进程、文件差异和外部服务记录。必要时立即撤权。登记中止或撤权都无法收回已发出的消息或已复制的材料 |
| 只看到“已收到”或复核未通过 | 要求交回可核验的结果，注明缺失的证据。退回时写清原因，另查工作是否已完成、下游是否已解锁。通过复核不会自动完成工作，退回也不会自动重开 |
| 预览已过期或计划提交后断线 | 用原计划编号重新执行 `owner plan show "$plan" --json`。若起草时连编号都没收到，用 `owner plan list` 查找。看清当前状态和差异再决定，别自动换成最新的证明重交 |
| 完成请求发出后没收到答复 | 保留请求文件、原身份和会话，在原工作区、世代与范围按 `request_id` 查回执。没有可见回执时结果仍可能未定，暂停依赖它的操作。不要重发或另建一次完成请求 |

表中的 `owner` 和变量只在练习 Bash 里有效。实际操作请看[核对提交结果](error-contract.md)、[调整和撤回共享计划](workspace-desk.md)、[终端操作](tui-daily.md)和 [MCP 权限与查询](mcp-daily.md)。

使用 mcbharness 时，先确认当前项目绑定的工作区、范围和角色。在已解包的目录里，用 `bin/mcbharness board --project "$PROJECT" status "$WORK"` 查看指定工作的分工和状态。`PROJECT` 是已绑定的项目目录。换项目、换程序或加载技能都不会替你改派工作。没有绑定或没有技能时，也可以按开头的委托用文字交接。
