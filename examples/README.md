# 用空目录生成一次发布准备工作区

<a id="用-vault-跟踪一次发布候选"></a>

在 Linux 上从当前源码构建。以下操作把默认 HOME 指向临时目录，运行结束后保留这个副本。需要 Bash 和 jq。个人资料、数据库和固定 UUID 都不放进示例目录。

## 建库与跨日

从仓库根目录依次运行。若只想检查整个流程，直接执行 `cargo xtask smoke resident`。它还会启动并重启真实 Daemon，核对回执、变化页、撤回和重新打开的结果。

```bash
cargo +stable build --locked -p mcbtodo --bin mcbtodo
bin=$(cd "${CARGO_TARGET_DIR:-target}/debug" && pwd)
demo=$(mktemp -d /tmp/tmp.XXXXXXXXXX)
demo_mcb() (
    : "${demo:?请先创建演练目录}"
    export HOME="$demo" XDG_CONFIG_HOME="$demo/config"
    export XDG_DATA_HOME="$demo/data" XDG_CACHE_HOME="$demo/cache" XDG_STATE_HOME="$demo/state"
    unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR XDG_RUNTIME_DIR
    "$bin/mcbtodo" "$@"
)
demo_day() {
    demo_mcb --timezone Asia/Shanghai "$@"
}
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

```bash
demo_mcb workspace head > "$demo/base.json"
printf '%s\n' "$b" "$a" "$b" |
    demo_mcb done --stdin --prepare > "$demo/request.json"
demo_mcb workspace apply < "$demo/request.json" > "$demo/receipt.json"
jq '{completed, unlocked, commit}' "$demo/receipt.json"
demo_mcb next --ids
demo_mcb workspace changes --after - < "$demo/base.json" | jq '.batches | length'
commit=$(jq -er '.commit' "$demo/receipt.json")
demo_mcb undo "$commit" --preview --json > "$demo/undo.json"
jq '{changes, conflicts}' "$demo/undo.json"
```

确认只有两件工作回到未完成，`conflicts` 为空。批量撤回需要先审阅，再提交原预览的证明。不要重复发送批量完成请求。

```bash
demo_mcb undo "$commit" --confirm "$(jq -er .proof "$demo/undo.json")"
demo_mcb workspace receipt "$(jq -er .request_id "$demo/request.json")" | cmp - "$demo/receipt.json"
demo_mcb next --ids
printf '演示库 %s\n' "$demo/.mcbtodo/vault"
```

第一次 `next` 只列发送通知，变化页含一笔提交。撤回后查原请求编号，回执相同，最后一次 `next` 只列编写说明。所有代码块按顺序在同一个 Bash 里执行。要在此库上保留常驻索引，在这个终端前台运行 `demo_mcb serve`，另一个终端使用相同的 `demo` 和 `bin` 路径，重新定义两个函数，用 `demo_mcb workspace head` 核对根。

<a id="用-workflow-路由测试结果"></a>

## 继续试用

- [提交与恢复手册](../docs/workspace-root.md)说明资源修订、Scope 收录和重试。[常驻工作区](../docs/workspace-resident.md)解释游标和增量追赶。
- [页表检查工作流](workflow/README.md)仍使用独立的 Markdown 测试环境，演示报告、人工审批和脚本错误分支。
