# 第一次用 mcbtodo 安排影展

字幕校对员和放映员各自有一张清单。校对员发现漏译时，放映员怎么知道要停下来？在一个工作区里，把「核对字幕」记为「全片试放」的前置工作。下面先试一次提前完成，再看确认与撤回如何影响两个人的下一步。

需要 Linux、Bash、jq 和[核心 0.12.0](../distro/README.md#按平台安装)。打开一个新的 Bash 窗口，在**同一个窗口**顺序执行。使用解压版时将解压出的 `usr/bin` **绝对路径**放在 PATH 最前。全程可以离线，不需要桌面或 AI 账号。已有库请先读[版本和备份](compatibility.md#已有工作区)。

## 建一间临时放映室

```bash
mcbtodo --version
jq --version
```

应看到 `mcbtodo 0.12.0` 和 jq 的版本号。若程序不对，用 `type -a mcbtodo` 查找同名安装，调整 PATH 后再开始。

```bash
demo=$(mktemp -d /tmp/tmp.XXXXXXXXXX) && cd "$demo"
printf '演练目录 %s\n' "$demo"
```

确认创建成功，记下打印的目录。这里选用 `/tmp` 下的短路径，便于稍后启动服务，避免超出 Unix 套接字路径长度。下面的函数只为演练命令设置 HOME 和配置目录。直接运行 `mcbtodo` 仍然会使用终端原来的环境。

**接续已有演练**时跳过建目录步骤。用 `read -r demo` 输入打印的绝对路径，执行 `cd "$demo"` 并确认 `pwd`。目录不存在或不属于你就停下。重新定义下面的函数，先用 `film workspace head` 核对根编号和进度。不要再次初始化。

```bash
film_env() (
  set -eu
  : "${demo:?请先创建演练目录}"
  [[ $demo =~ ^/tmp/tmp[.][[:alnum:]]+$ && -O $demo && ! -L $demo ]] || return 1
  cd "$demo" || return 1
  export XDG_DATA_HOME="$demo/data" XDG_CACHE_HOME="$demo/cache"
  export HOME="$demo" XDG_CONFIG_HOME="$demo/config" XDG_STATE_HOME="$demo/state"
  unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR
  "$@"
)
film() { film_env mcbtodo "$@"; }
```

若刚做完[首页试用](../README.md#试用单根工作区)，想沿用第 4 次提交，直接以它打印的演练目录作为 `demo`，定义函数后跳到[换到终端或桌面](#换到终端或桌面)。

## 看见依赖的影响

从别处跳到这里，请先[建临时目录并定义 film](#建一间临时放映室)。本节的前四条命令针对空库。

```bash
film workspace init 影展
sub=$(film add 核对字幕 --ids)
showing=$(film add 全片试放 --after "$sub" --ids)
film why "$showing"
film next
```

`--ids` 给出新工作的编号。两项都保留在库里，`why` 解释其中一项，`next` 只列出现在可开始的工作。此时版本号是 `#2`，`blocked by` 后的编号应等于 `echo "$sub"` 输出的编号。

```text
全片试放  [blocked]  unscheduled
核对字幕  [ready]  unscheduled
```

### 如果提前完成试放

在这个演练库里故意做一次不合法的写入。命令会失败，下面用 `if` 接住这个预期的失败。

```bash
if film done "$showing"; then
  echo '请停下检查库和前置关系'
else
  film workspace head | jq .seq
  film why "$showing"
fi
```

应提示 `invalid_request`，序列号还是 `2`。这个错误码本身无法指出具体的前置项。用 `why` 查看阻塞关系，先去核对字幕。若看见连接中断或结果未明，请按[写入结果](error-contract.md)核实，不能将它当作此次明确拒绝。

### 确认字幕已经核过

假设你核过成片，确认这项工作完成。保留回执，再看谁能开工。

```bash
film done "$sub" --json > completed.json
jq '{request_id, commit, unlocked}' completed.json
film next
```

`unlocked` 包含试放的工作编号，`next` 列出 `全片试放  [ready]`。系统没有替你播放影片。若校对来自 Agent，先[查看它交回的依据并复核](human-led-work.md)。指派、提交结果和审核通过都不会代替这次 `done`。

## 撤回一次完成

片尾漏了一句。先拿 `commit` 预览撤回哪些变化。演练中尚未完成试放，字幕也没有后续修改。

```bash
commit=$(jq -er .commit completed.json)
film undo "$commit" --preview --json > undo.json
jq '{changes, conflicts}' undo.json
```

应只有字幕从 `Completed` 变为 `Todo`，冲突列表为空。确认后提交刚才审阅的变化。

若刚才关过窗口，先按[接续已有演练](#建一间临时放映室)回到原目录。下段从保存的回执重新读出两个编号。仅当当前进度仍是 `#3`、刚才核对的预览仍匹配，且从未发送过确认时才继续。若已经发过确认，先查该次请求的回执和当前状态。

```bash
commit=$(jq -er .commit completed.json)
showing=$(jq -er '.unlocked[0]' completed.json)
film undo "$commit" --confirm "$(jq -er .proof undo.json)"
film why "$showing"
film workspace receipt "$(jq -er .request_id completed.json)" | jq .cursor.seq
film workspace head | jq .seq
```

试放重新受阻。最后两行分别是 `3` 和 `4`。原请求在第 3 次提交时确实成功了。撤回产生第 4 次提交，保留了当时的决定。**工作编号用来查工作，提交编号用来撤回，请求编号用来查回执。** 真实协作中若有人改过工作，先重读状态、重新预览，不能照搬旧 proof。

## 换到终端或桌面

上述 CLI 在没有服务时可逐次独占本机 SQLite 库。若要共用它，先在刚才的终端启动同一程序，保持前台运行。

```bash
printf '第二个窗口也要使用目录 %s\n' "$demo"
film serve
```

打开另一个 Bash 窗口，确保仍选中同一个核心。以下第一行会等待输入，粘贴刚才打印的**目录路径**，按回车。随后按[接续已有演练](#建一间临时放映室)切换目录并重新定义函数。

```bash
read -r demo
```

```bash
film workspace head
film why 全片试放
film tui
```

逐行执行。没有其他写入时 `head` 的 JSON 应包含 `"seq":4`，根编号与建库时相同，试放仍受阻。确认无误才执行最后一行。按 [TUI 影展练习](tui-daily.md#在影展中核对字幕)在 F8 选字幕，按 `x` 完成、`u` 撤回。若出现另一个库或初始化提示，先退出，核对路径和程序。

Linux 图形客户端可以在这个服务上继续。先按[配对表](compatibility.md#当前组合)核对安装，再在第二个窗口用同一个临时环境启动。桌面操作见[工作台指南](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#从桌面完成第一项工作)。macOS 和 Windows 请从桌面自己的空库演练开始，不需要运行 Linux 服务。

```bash
film_env mcbtodo-desktop
```

在桌面左侧选择「工作项」或按 F8。默认周历可能是空的，因为这两项工作都没有排期。选择「关系图」→「工作依赖」查看箭头。

这里保留图形会话需要的 `XDG_RUNTIME_DIR`。核心套接字在 `$demo/.mcbtodo/state`，客户端通过相同的 HOME 找到它。退出客户端，在第一个窗口按 Ctrl+C 停止服务。演练库仍留在打印的目录中。保留 `film` 函数，可以接着[在影展库里给一项工作分两段排期](workspace-segments.md)。[MCP 影展练习](mcp-first-run.md)会另开一个临时库。

## 同一库的两次观察

下图来自 Linux Desktop 0.13.0 与核心 0.12.0 的同一个演练库。箭头从字幕核对指向试放。左图是撤回后的状态。保持窗口打开，再从另一个终端完成字幕，右图中的试放就可以开始。

| 字幕待核对 | 已经确认完成 |
| --- | --- |
| ![核对字幕可开始，全片试放等待前置](images/film-before.png) | ![核对字幕已完成，全片试放可开始](images/film-done.png) |

[返回手册](README.md)
