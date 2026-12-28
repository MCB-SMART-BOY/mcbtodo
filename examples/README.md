# 用空目录生成一次发布准备工作区

<a id="用-vault-跟踪一次发布候选"></a>

在 Linux 上从当前源码构建。以下操作把默认 HOME 指向临时目录，运行结束后保留这个副本。需要 Bash 和 jq。个人资料、数据库和固定 UUID 都不放进示例目录。

## 建库与跨日

在仓库根目录用一个 Bash 按顺序执行。这个练习用 SQLite，独立于日常库。要一次检查全流程，可在 Linux 完整检出的[独立开发终端](../docs/engineering.md#从故障选入口)运行 `env -u MCB_SESSION TMPDIR=/tmp cargo +stable xtask smoke resident`，它还会启动并重启临时服务，核对回执、变化页、撤回和重开结果。

### 记录新库和程序的位置

只在新建练习时执行一次。以下使用主机默认编译目标，从 Cargo 读取实际输出目录。构建失败或未打印两行路径就停下。

```bash
cargo +stable build --locked -p mcbtodo --bin mcbtodo &&
  bin=$(cargo +stable metadata --locked --no-deps --format-version 1 |
    jq -er '.target_directory + "/debug"') &&
  test -x "$bin/mcbtodo" &&
  demo=$(mktemp -d /tmp/tmp.XXXXXXXXXX) &&
  printf 'demo=%s\nbin=%s\n' "$demo" "$bin"
```

保存两行等号右边的完整路径。`demo` 是临时 HOME，`bin` 是程序所在目录。两者都不用再补路径。

### 定义两个函数

每个终端都要定义一次。`demo_mcb` 在子进程里切换目录和环境，`demo_day` 另外指定显示时区。

```bash
demo_mcb() (
    set -eu
    : "${demo:?缺少练习目录}" "${bin:?缺少程序目录}"
    [[ $demo =~ ^/tmp/tmp[.][[:alnum:]]+$ && -d $demo && -O $demo && ! -L $demo ]] || return 1
    [[ $bin == /* && -x $bin/mcbtodo ]] || return 1
    cd "$demo" || return 1
    export HOME="$demo" XDG_CONFIG_HOME="$demo/config"
    export XDG_DATA_HOME="$demo/data" XDG_CACHE_HOME="$demo/cache" XDG_STATE_HOME="$demo/state"
    unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR XDG_RUNTIME_DIR
    "$bin/mcbtodo" "$@"
)
demo_day() {
    demo_mcb --timezone Asia/Shanghai "$@"
}
```

### 创建项目和两项前置工作

只在第一窗口新建空库时执行。要恢复演练，请跳到[第二个终端](#第二个终端)。

```bash
demo_mcb workspace init 我的工作
project=$(demo_mcb workspace scope 发布准备 --project | jq -er '.created[0]')
a=$(demo_mcb add 编写说明 --to "$project" --ids)
b=$(demo_mcb add 复核说明 --to "$project" --after "$a" --ids)
c=$(demo_mcb add 发送通知 --after "$b" --ids)
note=$(printf '# 发布准备\n\n确认示例可运行。\n' |
    demo_mcb workspace resource put --home "$project" | jq -er '.created[0]')
demo_mcb workspace link "$project" "$note"
demo_mcb workspace link "$a" "$note"
demo_mcb workspace link "$b" "$note"
demo_day due "$a" 2026-12-19
demo_day schedule "$a" 2026-12-19T23:00 2026-12-20T00:00
demo_day workbench --date 2026-12-20
demo_mcb why "$c"
```

第二天，编写说明已过期且需要重新安排。时间块在午夜结束，当日时间轴没有它。发送通知归根 Scope，依赖项目里的复核说明。它没有自己的 Markdown。读取正文用 `demo_mcb workspace resource read "$note"`。

## 批量完成与撤回

先读当前游标并准备请求。下段只生成文件，不改变工作状态。

```bash
demo_mcb workspace head > "$demo/base.json"
printf '%s\n' "$b" "$a" "$b" |
    demo_mcb done --stdin --prepare > "$demo/request.json"
printf '编写说明 %s\n复核说明 %s\n发送通知 %s\n' "$a" "$b" "$c"
jq . "$demo/base.json" "$demo/request.json"
```

核对 `base` 与刚才的游标相同。`actions` 里应只有 `done`，输入是复核、编写、复核三个编号，没有发送通知。这里故意把复核传了两次。**只有当你已经完成并确认这两项工作时**，才提交一次。若响应不明，用 `demo_mcb workspace receipt "$(jq -er .request_id "$demo/request.json")"` 查原请求。未查到回执就先停下核对，不要再提交。

```bash
demo_mcb workspace apply < "$demo/request.json" > "$demo/receipt.json"
jq '{completed, unlocked, commit}' "$demo/receipt.json"
demo_mcb next
demo_mcb workspace changes --after - < "$demo/base.json" | jq '.batches | length'
commit=$(jq -er '.commit' "$demo/receipt.json")
demo_mcb undo "$commit" --preview --json > "$demo/undo.json"
jq '{changes, conflicts}' "$demo/undo.json"
```

确认只有两件工作回到未完成，`conflicts` 为空。批量撤回需要先审阅，再提交原预览的证明。不要重复发送批量完成请求。

```bash
demo_mcb undo "$commit" --confirm "$(jq -er .proof "$demo/undo.json")"
demo_mcb workspace receipt "$(jq -er .request_id "$demo/request.json")" | cmp - "$demo/receipt.json"
demo_mcb next
demo_mcb workspace head
```

第一次 `next` 只列发送通知，变化页含一笔提交。撤回后查原请求编号，回执相同，最后一次 `next` 只列编写说明。记下最后一行工作区游标。如果要保留常驻索引，用当前终端运行 `demo_mcb serve`，保持它在前台。

## 第二个终端

新开 Bash，逐行执行下面两个命令，每次按回车后粘贴之前保存的对应路径，再回车。只输入等号右侧内容，不要额外加引号或 `/.mcbtodo/vault`。

```bash
read -r demo
read -r bin
```

回到[两个函数](#定义两个函数)一节，只重做函数定义。**跳过构建、新建目录和初始化**，直接核对原库。

```bash
demo_mcb workspace head
demo_mcb next
```

若两窗之间没有其他写入，`root`、`epoch`、`seq` 和 `digest` 应与前一个窗口记录的一致，下一项仍是编写说明。若路径丢失、库不存在或游标不符，停下核实，别用 `init` 补建。练习结束后在运行服务的窗口按 Ctrl+C。

<a id="用-workflow-路由测试结果"></a>

## 继续试用

- [提交与恢复手册](../docs/workspace-root.md)说明资源修订、Scope 收录和重试。[常驻工作区](../docs/workspace-resident.md)解释游标和增量追赶。
- [页表检查工作流](workflow/README.md)仍使用独立的 Markdown 测试环境，演示报告、人工审批和脚本错误分支。
