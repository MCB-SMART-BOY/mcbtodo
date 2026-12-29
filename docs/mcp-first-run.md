# 让助手查影展进度，由你决定何时试放

你在准备影展。「全片试放」必须等「核对字幕」完成。你在命令行决定工作状态，助手通过 MCP 读进度。最后撤回一次完成，看看助手会怎样回答。

| 你的操作 | 助手回答「现在能做什么」 | 全片试放 |
| --- | --- | --- |
| 建好两项工作 | 核对字幕 | 受阻 |
| 确认字幕已核对 | 全片试放 | 就绪 |
| 发现字幕版本不对，撤回刚才的完成 | 核对字幕 | 再次受阻 |

只想先熟悉任务和前置关系，可以从[第一个项目](first-project.md#看见依赖的影响)开始。已经有项目，想让助手交回待审结果，直接看[单任务执行](mcp-daily.md#allow-run)。

## 开一场独立的练习

准备 Linux、Bash、jq 和 [mcbtodo 0.12.2](compatibility.md#当前组合)。后半段的可选练习还需要 `uuidgen`。全程用真实的 SQLite 服务和 MCP 标准输入输出，由你扮演两方。无需模型、网络、API 密钥或先前的工作区。

在 Bash 里运行第一段。如果你刚解压了 Linux 归档，在解压目录把第一行换成 `program=$(realpath ./usr/bin/mcbtodo) &&`。成功后会进入一个临时 Bash。记下打印的练习目录。练习另建空库，使用 `/tmp` 下的短路径，以免后台服务的套接字路径过长。

```bash
program=$(type -P mcbtodo) &&
program=$(realpath "$program") &&
test -x "$program" && command -v jq >/dev/null &&
lab=$(mktemp -d /tmp/tmp.XXXXXXXXXX) &&
printf '练习目录 %s\n' "$lab" &&
env -i HOME="$lab" PATH="$PATH" FILM_HOME="$lab" MCB="$program" bash --noprofile --norc
```

后面的命令都在这个新 Bash 中分段运行。除两次预期的撤权拒绝外，若命令失败，先停下核对，别把下一段粘进日常终端。以下命令检查程序和工作区协议版本，创建空库，启动一个仅供练习的后台服务。退出练习 Bash 时服务随之停止。

```bash
set -euo pipefail
umask 077
cd "$FILM_HOME"
test "$HOME" = "$PWD"
"$MCB" --build-info | jq -e 'select(.version=="0.12.2" and .workspace_ipc==13)'
book="$HOME/book"
core() { "$MCB" --vault "$book" "$@"; }
core workspace init 影展练习
"$MCB" --vault "$book" serve >service.log 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for i in {1..100}; do
  if core shell </dev/null >/dev/null 2>&1; then break; fi
  sleep 0.05
done
core shell </dev/null
set +e
```

应看到版本信息和空库的 `seq: 0`。若启动检查失败，查看刚才打印的目录里的 `service.log`。先解决启动问题，再从一个新目录开始。

## 只允许助手看影展进度

新建一个名为「影展」的范围（Scope）。把两项工作都放进去，用第一项的编号指定第二项的前置。这里的 `core` 选练习库，`team` 还会选中影展范围。

```bash
scope=$(core workspace scope 影展 | jq -er '.created[0]')
team() { core --scope "$scope" "$@"; }
sub=$(team add 核对字幕 --ids)
show=$(team add 全片试放 --after "$sub" --ids)
printf '核对字幕 %s\n全片试放 %s\n' "$sub" "$show"
team whoami
team why "$show"
```

`why` 应显示 `全片试放  [blocked]`，并列出 `$sub` 的编号。接下来给助手独立账号和这一个范围的读权。票据留在临时目录，不打印内容。

```bash
user=$(core user add 影展助手 | jq -er .id)
grant=$(team grant "$user" --rights read | jq -er .id)
ticket="$HOME/reader.session"
session=$(team session open "$user" --out "$ticket" | jq -er .id)
```

用下面的函数扮演 MCP 客户端。每次调用都用同一张票据开一个新进程，发一条 JSON-RPC 请求。收到协议错误或工具错误会输出错误信息并返回失败。函数中的 `id:1` 只配对这一问一答。

```bash
mcp() {
  local name=$1 args=$2
  shift 2
  jq -cn --arg name "$name" --argjson args "$args" '{
    jsonrpc:"2.0", id:1, method:"tools/call",
    params:{name:$name, arguments:$args, _meta:{
      "io.modelcontextprotocol/protocolVersion":"2026-07-28",
      "io.modelcontextprotocol/clientCapabilities":{}
    }}
  }' | MCB_SESSION="$ticket" team mcp serve "$@" |
  jq -ce 'if .jsonrpc!="2.0" or .id!=1 then error("应答编号不符")
    elif .error then error(.error|tostring)
    elif .result.isError then error(.result.structuredContent|tostring)
    elif (.result.structuredContent|type)!="object" then error("缺少工具结果")
    else .result.structuredContent end'
}
mcp daily_whoami '{}'
```

把返回值与刚才的 `team whoami` 对照。两者的 `cursor.root`、`cursor.epoch` 和 `scope` 应相同，`user.id` 应不同。助手名为「影展助手」，`rights` 只有 `read`。如果身份或范围不符，先停下检查票据。

```bash
next_up() { mcp daily_next '{}' | jq -r '.rows[].item.title'; }
why_show() {
  mcp daily_why "$(jq -cn --arg id "$show" '{target:$id}')" |
    jq '.rows[0] | {ready, blocked_by}'
}
next_up
why_show
```

第一条应答为「核对字幕」。第二条的 `ready` 为 `false`，`blocked_by` 中只有字幕的编号。

## 你确认完成，助手再查一次

假设你已看过样片并确认字幕正确。先准备一份完成请求，核对 `actions` 只有一个 `done`，目标是 `$sub`。此时试放仍受阻。

```bash
team --prepare workspace done "$sub" > done.json
jq . done.json
request=$(jq -er .request_id done.json)
```

**确认目标后只提交一次。** 回执的 `completed` 应含字幕编号，`unlocked` 应含试放编号。助手这次看到「全片试放」，`ready` 为 `true`，`blocked_by` 为空数组。

```bash
team workspace apply < done.json > receipt.json
jq '{request_id, commit, completed, unlocked}' receipt.json
next_up
why_show
```

如果应答丢失，保留 `done.json`，只查 `team workspace receipt "$request"`。核对请求号、工作和实际结果。未确认前不要重发或继续撤回。恢复时请把查到的回执另存到新文件。后面的撤回需要读取已确认回执中的 `commit`，请将后文的 `receipt.json` 改成该文件名。

## 撤回这次完成

假设你发现拿到的是旧版字幕。用刚才的**提交编号**准备撤回。请检查 `actions[0].commit` 与完成回执中的 `commit` 相同。

```bash
commit=$(jq -er .commit receipt.json)
team --prepare workspace undo "$commit" > undo.json
jq . undo.json
```

决定撤回时再执行下一段。应看到 `reopened` 中有字幕编号，助手又只看到「核对字幕」可做，试放的 `ready` 又变成 `false`。

```bash
team workspace apply < undo.json > undone.json
jq '{commit, reopened}' undone.json
next_up
why_show
team workspace receipt "$request" | cmp - receipt.json
```

末行用最初的**请求编号**查当时的回执。成功时 `cmp` 没有输出。撤回追加了一次新提交，原回执仍然保留。若撤回的应答丢失，查询 `undo.json` 里的 `request_id`。若后续修改导致冲突，先查看当前工作，别覆盖别人的调整。

结束只读委托。撤销这份唯一的授权后，期待 `next_up` 报 `permission_denied`。实际项目还要检查该用户是否有独立的团队授权。

```bash
core revoke "$grant"
next_up
core session close "$session"
```

到这里可以直接[结束练习](#结束练习)。想让助手先提交一份可拒绝的建议，见[起草计划](mcp-daily.md#先交一份可以拒绝的草稿)。

## 让助手交回待审结果

这段练习可选。现在字幕重新处于待办。你打算让助手核对新版字幕，只交回检查结果，由你复核。此段使用 [`--allow-run` 单任务连接](mcp-daily.md#allow-run)。仅在这个临时目录模拟可信宿主和受托者。**底层票据有普通读写权限，只把五个工具的连接交给受托者。** 如果对方能打开票据文件或启动其他程序，仅限制工具无法隔离同一系统账号下的访问。

先检查 `uuidgen` 可用。上一步已经收回助手的读权，指派前需由你重新给该成员授权。以下命令授予影展范围的普通读写权限，再准备一份指派请求。核对执行者是 `$user`，复核人是 `me`。这个例子会替换已有的指派和观察者。

```bash
if ! command -v uuidgen; then echo '请先准备 uuidgen，练习到此结束'; exit 1; fi
grant=$(team grant "$user" --rights read,write | jq -er .id)
team --prepare workspace assign "$sub" "$user" > assign.json
jq . assign.json
```

如果决定不再委托，请执行 `core revoke "$grant"` 收回读写权，直接结束练习。确认指派后只提交一次。

```bash
team workspace apply < assign.json > assigned.json
jq -e --arg key "$(jq -er .request_id assign.json)" \
  'select(.request_id==$key and .commit!=null) | {request_id, commit}' assigned.json
```

上面应打印原请求号和提交编号。若指派没收到应答，只查 `team workspace receipt "$(jq -er .request_id assign.json)"`。确认已指派，再给成员签发新票据，启动单任务连接。

```bash
ticket="$HOME/runner.session"
session=$(team session open "$user" --out "$ticket" | jq -er .id)
runner() { mcp "$1" "$2" --allow-run "$sub"; }
runner run_status '{}' > ready.json
jq . ready.json
```

确认 `item` 是字幕编号，`user`、`session`、`scope`、根和世代均匹配，且 `can_start=true`。先保存运行号、请求号和当前游标，再申请开始。运行号只生成一次，后续查询保留原文件。

```bash
run=$(uuidgen)
jq --arg run "$run" --arg key "$(uuidgen)" \
  '{base,run:$run,request_id:$key}' ready.json > start.json
runner run_start "$(cat start.json)"
```

收到 `running` 才开始工作。若失联，用同一会话查原请求。下面的查询会在新 MCP 进程中读取首次提交的回执，可以在收到成功应答后练习。比对请求号、运行号、工作编号和操作，确认无误后再看当前状态。

```bash
runner run_receipt "$(jq -c '{request_id,run,operation:"start"}' start.json)"
runner run_status '{}' > active.json
jq '{can_finish,run}' active.json
```

只在 `can_finish=true` 且 `run` 仍是本轮编号时交回结果。这里模拟核对完成。若没有开工或结果仍待核对，请停止操作，交给负责人处理。

```bash
jq --arg key "$(uuidgen)" \
  '{base,run,request_id:$key,success:true,result:"模拟校对完成，请复核新版字幕。"}' \
  active.json > finish.json
runner run_finish "$(cat finish.json)"
```

成功应为 `pending_review`。若丢失应答，只查原请求，操作改为 `finish`。没有对应回执时停下，不重交。你可以用管理身份核对记录。

```bash
runner run_receipt "$(jq -c '{request_id,run,operation:"finish"}' finish.json)"
team show "$sub" --json | jq '.rows[0].item | {status, runs:.execution.runs}'
team why "$show"
```

你应看到字幕仍是 `todo`，运行记录待审，试放仍受阻。按[人工复核与接管](human-led-work.md)决定通过或退回。完成字幕仍由人另行决定。确认已核完两个回执后，撤销这份授权并关闭会话。下面在撤销授权和关闭会话之间再查一次结束回执。预期查询会被拒绝，之前核实的提交仍然有效。

```bash
core revoke "$grant"
runner run_receipt "$(jq -c '{request_id,run,operation:"finish"}' finish.json)"
core session close "$session"
```

## 结束练习

在练习 Bash 中执行 `exit`。后台服务随之停止，终端回到原来的环境。临时目录会保留练习库和已关闭的票据文件。只在确认没有未决写入、无需再查记录后，删除最初记下的那个练习目录。不要把整个目录上传到问题报告中。

在自己的项目接入客户端前，先[按任务选择连接和授权](mcp-daily.md)。处理丢失的应答见[核对结果](error-contract.md)。
