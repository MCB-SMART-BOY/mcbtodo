# 从空目录完成一批工作，再按原请求重试

用 `mcbtodo workspace` 管理默认 SQLite 根，或加 `--vault 路径` 指定另一处。Linux 上的[日常命令和 Daemon](workspace-resident.md)使用相同请求、回执和游标。未运行服务时，所有者命令可独占打开本地根。[具名会话](scope-shell.md)要求 Daemon 在线。工作区完整快照与日志属于管理数据，包含用户、授权及会话校验值，请勿用作公开导出。除 `resource read` 输出原文外，`workspace` 的正常结果均为 JSON。

**已有工作区先核对路径。** 显式指定 `--vault` 优先。省略时沿用桌面记住的本机选择，选中的目录缺失或根身份变化时请重新选择。尚无选择时先检查 `~/.mcbtodo/vault`。若该处没有单根工作区，还会查找原桌面入口建立的 `~/.mcbtodo/desktop-workspace`。用 `mcbtodo-desktop --choose` 查看或切换目录。

**从 0.3.1 升级。** 停掉旧服务，保留完整旧根、配套 WAL 和原程序。新版桌面识别可转换的清单后，选择「升级到新目录」，由核验过的同版 `mcbtodo` 转换并打开新根。命令行可用 `mcbtodo upgrade 源根 新根`，再用 `mcbtodo --vault 新根 workspace head` 核对。源目录保持不变，旧会话与授权在新根失效。切换、验证和中断处理见[升级旧 SQLite 工作区](migration.md#升级旧-sqlite-工作区)。Markdown 库不会自动导入。

**从空目录试用。** 以下演练隔离 HOME 和配置，保留原库。建库前停用同一 HOME 下的 Daemon。TUI、桌面和 MCP 共用[范围会话和计划](workspace-desk.md)。现已支持[离线备份与换机恢复](migration.md#单根-sqlite-换机演练)。工作流和跨设备同步仍待接入。

## 建库和组织工作

从仓库根目录开始。以下代码块按顺序在同一个 Bash 里运行，需要 jq。先编译本次检出的 CLI。请求文件保存在临时目录里，和演示库分开。

```bash
cargo build --locked -p mcbtodo --bin mcbtodo
demo=$(mktemp -d)
vault="$demo/library"
mcb_workspace() {
    HOME="$demo" XDG_CONFIG_HOME="$demo/config" "${CARGO_TARGET_DIR:-target}/debug/mcbtodo" --vault "$vault" workspace "$@"
}
printf '演示目录 %s\n' "$demo"
mcb_workspace init 研发
mcb_workspace head
```

`init` 接受新路径或空目录。工作区本身就是根 Scope。初始游标的 `root` 是它的 UUID，`epoch` 标识世代，`seq` 从 0 开始。重试时请保留含 `digest` 的完整游标。`.mcb/` 下的声明、数据库、`confirmed` 确认记录和资源库都由程序管理。正常关闭后 `-wal` 与 `-shm` 可能消失。请勿自行修改或单独复制控制文件。

## 按日期找项目

给 Rust OS 建一个项目 Scope。活动期从 2026 年 11 月 20 日到 2027 年 3 月 1 日，首尾两天都算。先把截止日定在活动期最后一天，再将截止日推迟两周。

```bash
project=$(mcb_workspace scope 'Rust OS' --project --from 2026-11-20 \
    --through 2027-03-01 --due 2027-03-01 | jq -er '.created[0]')
mcb_workspace project "$project" --due 2027-03-15
mcb_workspace scopes --on 2027-03-01
mcb_workspace scopes --on 2027-03-02
mcb_workspace scopes --on 2027-03-15
```

3 月 1 日按活动期找到项目。3 月 2 日返回空数组。3 月 15 日按截止日再次找到它。两者重合时只列一次。项目日期不占用日历时间，也不更改下属工作的安排。想保留具体时段，请安排对应工作。

- 只用 `--project` 可以先建未定日期的项目。`workspace scopes` 列出可见范围，普通 Scope 的 `project` 为 `null`，项目的 `project` 包含 `active` 和 `due`。未限定 Scope 的 MCP 连接可给 `workspace_scopes` 传入 `date`。
- 所有者用 `workspace project ID --from 日期 --through 日期` 调整活动期，两端须一起给出。用 `--clear-active` 或 `--clear-due` 清除对应字段。省略的字段保留原值。日期均为 `YYYY-MM-DD`。

## 组织项目内的工作

给项目嵌套一个评审范围。让“发布”依赖“审阅”，“审阅”又依赖“写稿”。

```bash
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
| 外部 SQLite 检查后 WAL 消失 | 当前格式用 `workspace head` 打开根并核对已知回执。正常检查点可以通过。若提示已确认历史缺失、确认记录损坏或资源校验失败，停写、保留原件，按[恢复流程](migration.md#单根-sqlite-换机演练)在新位置验证备份。0.3.1 旧格式缺少配套 WAL 时不能升级 |
| 从备份恢复后旧游标或计划确认失败 | 用新根重新读取状态和计划。之前的回执仍可按请求 ID 查询，旧请求不能在新世代重交，原有会话和授权需要重新签发 |
| 建库中断 | 先试 `head` 确认根能否打开。若报告遗留的 `.mcb-init`，保留原目录检查，在另一个新路径建库。不要自行重命名暂存目录 |
| 没有实际变更 | 回执中 `commit` 为空，提交序号不前进。原请求可以查回同一决定 |
| 同一请求 ID 的内容不同 | 找回原请求核对。修改业务意图后生成新请求 |
| 尚未提交的请求基于旧游标 | 用 `show` 检查变化并重新准备，避免直接替换旧请求的 `base` |

演示请求可能包含完整正文。实际使用时将待重试请求保存在自己能控制的位置，并保留到结果核对完成。完整格式和长期目标见 [Vault 标准](vault-standard.md)。
