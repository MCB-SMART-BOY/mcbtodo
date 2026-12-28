# 用 Rust 客户端确认字幕，再看试放是否就绪

放映员等待校对员完成「核对字幕」。先让 SDK 读取这两项工作，取消一次预览，再由人确认提交。撤回完成后，用同一个请求编号查回执，看看**当时保存了什么**和**现在能做什么**为何不同。

这份练习使用 Linux、Bash、jq、最新稳定版 Rust 和 [mcbtodo 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0)。两个终端的 PATH 都要能找到同一份核心程序。若使用 Linux 解压包，先把其中 `usr/bin` 的绝对路径放进 PATH。无需桌面、模型或真实账号。只想用命令行做一次练习，可直接读[第一次安排影展](../../docs/first-project.md#看见依赖的影响)。

## 终端 A · 启动空库

在任意空目录运行 `mcbtodo --build-info`。核对 `version` 为 `0.12.0`、`workspace_ipc` 为 `13` 后执行下列命令。记下第一行的临时目录，保持服务在前台运行。

```bash
demo=$(mktemp -d /tmp/film.XXXXXXXX) &&
  echo "$demo" &&
  env -i HOME="$demo" PATH=/usr/bin:/bin "$(command -v mcbtodo)" workspace init 影展 &&
  env -i HOME="$demo" PATH=/usr/bin:/bin "$(command -v mcbtodo)" serve
```

这里只在新目录创建 SQLite 工作区。已有库请先读[版本和备份](../../docs/compatibility.md#已有工作区)。若服务退出，保留 `demo`，排查后只重启最后一条 `serve` 命令。

## 终端 B · 编译并连接

选择一个包含示例 `Cargo.toml` 的目录。后续步骤都在终端 B 的这个目录执行。

| 手头的文件 | 从哪里运行 | Cargo 将使用什么 |
|---|---|---|
| GitHub Release 的 `mcbtodo-client-0.13.0.tar.gz` | 解压后进入 `mcbtodo-client-0.13.0/` | 随包的六个 mcbtodo 包。其他依赖需联网下载或提前缓存 |
| mcbtodo 源码 | 从仓库根目录进入 `examples/sdk-daily/` | [独立工作区](Cargo.toml)和仓内 SDK |

先单独执行下一行，粘贴终端 A 打印的 `/tmp/film.…` 绝对路径，按回车。

```bash
read -r demo
```

下面的检查应显示 `socket OK`。若没有，先核对服务是否还在运行、路径是否完整、两边是否使用同一系统账号。后续命令遇错时停在当前一步。

```bash
socket="$demo/.mcbtodo/state/mcbtodo-daemon.sock"
root="$demo/.mcbtodo/vault"
[[ -S "$socket" && -d "$root" ]] && echo 'socket OK'
```

```bash
cargo build --locked --target-dir "$demo/client"
core=$(command -v mcbtodo)
film_cli() { env -i HOME="$demo" PATH=/usr/bin:/bin "$core" "$@"; }
film_sdk() { env -i HOME="$demo" PATH=/usr/bin:/bin "$demo/client/debug/sdk-daily" "$socket" "$root" "$@"; }
film_sdk
```

看到 `0 visible items at sequence 0` 就已经完成一次只读连接。若数字不同，先查清连接的目录。`film_cli` 调用核心程序，`film_sdk` 运行刚才编译的[独立客户端](src/main.rs)。两者共用本次演练的临时 HOME。

## 两项工作，只有一项就绪

```bash
sub=$(film_cli add 核对字幕 --ids)
showing=$(film_cli add 全片试放 --after "$sub" --ids)
film_sdk
film_cli why "$showing"
film_cli next
```

应看到 `2 visible items at sequence 2`。`全片试放  [blocked]` 的 `blocked by` 编号等于 `echo "$sub"` 输出的字幕编号。`next` 只列出 `核对字幕  [ready]`。看板行数包括受阻和已完成的工作。

## 先取消，再由人确认

```bash
film_sdk preview "$sub"
film_sdk complete "$sub"
```

第一条结束于 `preview only`。第二条重新读取看板并展示本次变更。**先直接按回车**，应看到 `cancelled before submission`。单独执行 `film_sdk`，序列仍为 2。

确认上一步已经取消后，再执行一次下面的命令。核对标题、`Todo → Completed` 和版本，记下屏幕上的请求编号。愿意提交时，输入本次完整请求编号并按回车。

```bash
film_sdk complete "$sub"
```

正常输出形如 `saved request … in commit …`。若程序断开或报告 `remains pending`，保留提交前记下的请求编号，直接进行下一步核对。**不要再次执行 `complete` 来判断上次是否成功。**

## 查回执，再撤回这次完成

单独执行下一行，粘贴刚才的**请求编号**，按回车。

```bash
read -r request
```

```bash
film_sdk receipt "$request"
```

核对回执与原请求一致。无权访问、未见回执或连接失败时，保留原身份和编号，按[未决写入](../../docs/client-sdk.md#五种日常写入结果)核对，先停在这里。成功后继续。

```bash
film_cli next
film_cli workspace receipt "$request" > "$demo/saved.json"
jq '{request_id, commit, unlocked}' "$demo/saved.json"
```

`全片试放  [ready]` 表示可以开始试放。`unlocked` 里是试放的工作编号。若发现漏译，先用这次完成的**提交编号**预览撤回。

```bash
commit=$(jq -er .commit "$demo/saved.json")
film_cli undo "$commit" --preview --json > "$demo/undo.json"
jq '{changes, conflicts}' "$demo/undo.json"
```

预期只有字幕从 `Completed` 变回 `Todo`，冲突列表为空。本人同意撤回后才执行下一段。若基线已过期，重读当前状态并重新审阅，不能套用旧凭据。

```bash
film_cli undo "$commit" --confirm "$(jq -er .proof "$demo/undo.json")"
film_cli why "$showing"
film_sdk receipt "$request"
film_cli workspace receipt "$request" | jq .cursor.seq
film_sdk
```

试放重新显示 `[blocked]`。回执仍指向第 3 次提交，最后一行是 `2 visible items at sequence 4`。撤回追加了一次变更，之前完成字幕的记录仍然存在。

回到终端 A，按 Ctrl+C 停止服务。确认无需再查回执后，可以删除本次打印的临时目录。它包含测试工作区、设备凭据、撤回凭据和编译产物，请勿公开。

## 把练习接入自己的应用

- [SDK 指南](../../docs/client-sdk.md#读写与恢复)讲解如何在写入前保存私有核对标记，以及为何刷新失败时只需再读。
- [跨进程测试](tests/roundtrip.rs)覆盖断流、旧版本确认和撤权。使用源码时，在仓库根目录运行 `cargo xtask smoke sdk`，由演练程序提供测试数据和服务。单独运行 `cargo test` 会跳过需要该环境的测试。
