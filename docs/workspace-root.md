# 从空目录完成一批工作，再按原请求重试

用 `mcb workspace` 管理默认 SQLite 根，或加 `--vault 路径` 指定另一处。Linux 上的[日常命令和 Daemon](workspace-resident.md)使用相同请求、回执和游标。未运行服务时，所有者命令可独占打开本地根。[具名会话](scope-shell.md)要求 Daemon 在线。工作区完整快照与日志属于管理数据，包含用户、授权及会话校验值，请勿用作公开导出。除 `resource read` 输出原文外，`workspace` 的正常结果均为 JSON。

**先在空目录试用。** 默认路径是 `~/.mcbtodo/vault`。建库前停用同一 HOME 下的 Daemon。现有 Markdown 库和以前的实验库不会自动升级。TUI、桌面和 MCP 共用[范围会话和计划](workspace-desk.md)。工作流、同步和正式备份尚未迁入。以下演练隔离 HOME 和配置，保留原库。

## 建库和组织工作

从仓库根目录开始。以下代码块按顺序在同一个 Bash 里运行，需要 jq。先编译本次检出的 CLI。请求文件保存在临时目录里，和演示库分开。

```bash
cargo build --locked -p mcbtodo --bin mcb
demo=$(mktemp -d)
vault="$demo/library"
mcb_workspace() {
    HOME="$demo" XDG_CONFIG_HOME="$demo/config" "${CARGO_TARGET_DIR:-target}/debug/mcb" --vault "$vault" workspace "$@"
}
printf '演示目录 %s\n' "$demo"
mcb_workspace init 研发
mcb_workspace head
```

`init` 接受新路径或空目录。工作区本身就是根 Scope。初始游标的 `root` 是它的 UUID，`epoch` 标识世代，`seq` 从 0 开始。重试时请保留含 `digest` 的完整游标。系统管理 `.mcb/manifest.toml`、`.mcb/workspace.sqlite3`、相邻的 `-wal` 与 `-shm` 文件和 `.mcb/objects/sha256/`，不要直接修改这些文件。

创建一个项目和嵌套的评审范围。让“发布”依赖“审阅”，“审阅”又依赖“写稿”。

```bash
project=$(mcb_workspace scope 发布准备 --project | jq -er '.created[0]')
review=$(mcb_workspace scope 评审 --home "$project" | jq -er '.created[0]')
write=$(mcb_workspace add 写稿 --home "$project" | jq -er '.created[0]')
check=$(mcb_workspace add 审阅 --home "$review" --requires "$write" | jq -er '.created[0]')
publish=$(mcb_workspace add 发布 --requires "$check" | jq -er '.created[0]')
mcb_workspace move "$publish" "$project"
mcb_workspace collect "$review" "$write"
mcb_workspace show | jq '{scopes, items, members, relations}'
mcb_workspace remove "$review" "$write"
```

- `--home` 指定唯一的管理范围，省略时新对象归根。用 `move` 调整 Scope、工作或资源的归属，不能移动根或形成归属环。
- `collect` 把对象也列在另一个 Scope 中，`remove` 只解除这个成员关系。上例中“写稿”仍归项目。
- `--requires` 可重复，允许引用同一根下其他 Scope 的工作。引用和操作对象都用 UUID。新建时也可以通过 `--id` 指定对象 UUID。

## 一个文档供多处使用

正文从标准输入读取，当前接受最多 8 MiB 的 UTF-8 文本，默认媒体类型为 `text/markdown`。工作状态由业务操作决定，正文中的复选框不会完成工作。

```bash
note=$(printf '# 发布说明\n\n- [x] 第一稿\n' |
    mcb_workspace resource put --home "$project" | jq -er '.created[0]')
mcb_workspace link "$project" "$note"
mcb_workspace link "$write" "$note"
mcb_workspace link "$check" "$note"
revision=$(mcb_workspace show | jq -er --arg id "$note" '.resources[] | select(.id == $id) | .revision')
printf '# 发布说明\n\n已修订。\n' |
    mcb_workspace resource put --id "$note" --revision "$revision"
mcb_workspace resource read "$note"
mcb_workspace resource read "$note" --revision "$revision"
```

两次读取依次得到新正文和第一稿。更新已有资源要同时提供资源 ID 和刚核对过的当前修订 ID。若修订已过期，先重读正文并处理差异。修改资源归属另用 `move`。这里没有文件监听，从编辑器保存到普通文件后需显式提交。

## 批量完成，模拟丢失应答

先把审阅和写稿按相反的依赖顺序交给 `done`。`--stdin` 每个非空行读一个 UUID。也可直接用 `done "$check" "$write"`。一次至多 1,024 项，缺少未完成的前置会拒绝整批。

```bash
printf '%s\n' "$check" "$write" |
    mcb_workspace done --stdin --prepare > "$demo/request.json"
jq . "$demo/request.json"
request=$(jq -er '.request_id' "$demo/request.json")
mcb_workspace apply < "$demo/request.json" > /dev/null
mcb_workspace receipt "$request" > "$demo/receipt.json"
jq '{commit, cursor, completed, unlocked, events}' "$demo/receipt.json"
mcb_workspace apply < "$demo/request.json" > "$demo/retry.json"
cmp "$demo/receipt.json" "$demo/retry.json"
```

`--prepare` 生成待提交请求，业务校验在 `apply` 时完成。这里故意丢弃第一次应答。下一进程按 `request_id` 查回结果，再用原请求重试。`cmp` 成功时没有输出。应看到 `completed` 依次列出写稿和审阅，`events` 中两条事件共用一次提交序号，`unlocked` 只列发布。

## 撤回和核对历史

```bash
commit=$(jq -er '.commit' "$demo/receipt.json")
mcb_workspace undo "$commit"
mcb_workspace apply < "$demo/request.json" > "$demo/after-undo.json"
cmp "$demo/receipt.json" "$demo/after-undo.json"
mcb_workspace show | jq '{cursor, items, events}'
```

`undo` 接受完成批次的 **提交 ID**。它会追加一次提交和两条重新打开的事件，保留之前的完成事件。若目标工作已有影响撤回的后续修订，或还有已完成的后继依赖它，撤回会失败。当前只支持整批撤回完成操作。

撤回后再次提交原请求仍会得到当初的成功回执，工作保持待办。用 `head` 或 `show` 看现在的状态。若确实要再次完成，重新生成请求。

## 怎样组装或重试请求

创建对象、调整归属、收录或移除成员、提交资源和建立文档关联可以合在一次 `apply` 中。下面生成两项工作的请求，第二项引用同一批中的第一项。先核对两份草稿的游标一致，再把它们合为一份尚未提交的请求。

```bash
mcb_workspace add 归档 --prepare > "$demo/first.json"
archive=$(jq -er '.actions[0].id' "$demo/first.json")
mcb_workspace add 通知 --requires "$archive" --prepare > "$demo/second.json"
jq -es 'select(.[0].base == .[1].base) |
    .[0] + {actions: (.[0].actions + .[1].actions)}' \
    "$demo/first.json" "$demo/second.json" > "$demo/setup.json"
jq . "$demo/setup.json"
mcb_workspace apply < "$demo/setup.json"
```

`apply` 接受一个完整 JSON 请求，最多 64 MiB、1 至 4,096 个动作。未知字段会被拒绝。变化数组最多 32 MiB。批量完成、重开与撤回各自独占一次请求，不能与其他动作混在一起。

| 遇到的情况 | 做法 |
| --- | --- |
| 应答中断或进程重启 | 先用 `receipt` 查请求 ID。仍需重试时，把保存的同一份请求交给 `apply`。再次运行快捷写命令会创建新请求 |
| 工作区正在使用 | 等另一进程释放工作区，再尝试原操作。不要删除目录或锁文件来抢占 |
| 提示 WAL 缺失或不完整 | 停止写入，原地保留现状。只在隔离副本里恢复同一时点的整组文件并复核头与已知回执。不要手建空文件、混用其他库的 WAL 或用外部工具执行截断 |
| 建库中断 | 先试 `head` 确认根能否打开。若报告遗留的 `.mcb-init`，保留原目录检查，在另一个新路径建库。不要自行重命名暂存目录 |
| 没有实际变更 | 回执中 `commit` 为空，提交序号不前进。原请求可以查回同一决定 |
| 同一请求 ID 的内容不同 | 找回原请求核对。修改业务意图后生成新请求 |
| 尚未提交的请求基于旧游标 | 用 `show` 检查变化并重新准备，避免直接替换旧请求的 `base` |

演示请求可能包含完整正文。实际使用时将待重试请求保存在自己能控制的位置，并保留到结果核对完成。完整格式和长期目标见 [Vault 标准](vault-standard.md)。
