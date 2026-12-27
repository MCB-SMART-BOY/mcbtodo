# 把工作交给 Agent，自己决定何时完成

准备发一份活动通知。场地确认单写着「19:30 开始」，通知草稿写的是「19:00 开始」。你想请 Agent 找出差异、建议何时校对，但要自己核对原件、改稿、决定何时发布。

在 mcbtodo 里建两项工作，让「发布通知」依赖「核对活动时间」。这样，即使助手说“已处理”，你仍能看到发布在等哪一步。**先看原件和修订稿，确认无误后再完成核对。** 解锁发布只意味着这项工作可以开始。

## 先把要求说清楚

只需要校对意见时，给助手一段可以分享的文字就够了。下面的委托可直接复制到任意会话，也可以交给同事。无需安装技能、连接工作区或交出账号。

> 请校对这两句。场地确认单为「19:30 开始」，通知草稿为「19:00 开始」。列出不一致的原文，给出一句修订建议。只读这两句，不改文件、不发送通知、不完成工作。如果不能判断哪份材料有效，说明需要我核对什么。

一份可验收的回复会指出两个时间相差 30 分钟，建议把草稿改成「19:30 开始」，并提醒你核对确认单是否为最新版本。若只收到“已检查”，要求补交原句和改动依据。换一位助手时，交给它同一项工作的编号、已核实的事实和剩余问题即可。

需要助手进入项目时，再选合适的入口。

| 需要做什么 | 你要决定什么 |
| --- | --- |
| 在本机项目里工作 | 先核对 [Desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md) 中选中的目录、程序和要发送的材料。程序可能用本机账号读写文件，仍要遵守它自己的权限与审批。工作区授权不能限制程序在系统里的全部操作 |
| 让助手单独查看或起草 | 在[指定范围](scope-authorization.md)给独立用户发会话。只看工作给 `read`，需要保存计划才加 `draft`。把 `decide` 和 `write` 留给负责决定和提交的人 |
| 登记分工和复核 | 在启用团队功能的桌面端，从工作详情的「分工」指派执行者与复核人。填 Agent 名称只登记标签，不会启动程序或授予权限。成员账号执行和复核另需写权，[执行记录](workspace-root.md#指派与实际执行)与工作完成分开保存 |

同一账号下换一个输入程序，工作区仍可能把操作记在你名下。需要独立归责时，先核实助手实际使用的身份。对话中不要粘贴会话票据、密钥或未获准分享的原件。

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

`--prepare` 只生成请求。核对 `base` 里的根和世代，确认唯一动作是 `done`，`items` 中只有核对工作的编号。确认后提交一次。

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

## 中途接管或断线时

| 发生了什么 | 先做什么 |
| --- | --- |
| 助手越界或需要换人 | 停止继续派发，到实际运行程序里中止任务，核对进程、文件差异和外部服务记录。必要时立即撤权。登记中止或撤权都无法收回已发出的消息或已复制的材料 |
| 只看到“已收到”或复核未通过 | 要求交回可核验的结果，注明缺失的证据。退回时写清原因，另查工作是否已完成、下游是否已解锁。通过复核不会自动完成工作，退回也不会自动重开 |
| 预览已过期或计划提交后断线 | 用原计划编号重新执行 `owner plan show "$plan" --json`。若起草时连编号都没收到，用 `owner plan list` 查找。看清当前状态和差异再决定，别自动换成最新的证明重交 |
| 完成请求发出后没收到答复 | 保留请求文件、原身份和会话，在原工作区、世代与范围按 `request_id` 查回执。没有可见回执时结果仍可能未定，暂停依赖它的操作。不要重发或另建一次完成请求 |

表中的 `owner` 和变量只在练习 Bash 里有效。实际操作请看[核对提交结果](error-contract.md)、[调整和撤回共享计划](workspace-desk.md)、[终端操作](tui-daily.md)和 [MCP 权限与查询](mcp-daily.md)。使用 mcbharness 或其他工作流时，也可以按开头的委托手动交接。发现技能、选中程序和获得工作区权限分别由不同的步骤完成。
