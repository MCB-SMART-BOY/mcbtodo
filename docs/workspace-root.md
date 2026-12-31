# 从空目录完成一批工作，再查原回执

用 `mcbtodo workspace` 管理默认 SQLite 根，或加 `--vault 路径` 指定另一处。Linux 上的[日常命令和 Daemon](workspace-resident.md)使用相同请求、回执和游标。未运行服务时，持有本机管理绑定的账号可独占打开本地根。[具名会话](scope-shell.md)要求 Daemon 在线。工作区快照与日志属于管理数据，包含用户、授权及会话信息，请勿用作公开导出。除 `resource read` 输出原文外，`workspace` 的正常结果均为 JSON。

**已有工作区先核对路径。** 显式指定 `--vault` 优先。省略时沿用已保存的本机选择，选中的目录缺失或根身份变化时请重新选择。尚无选择时先检查 `~/.mcbtodo/vault`。若该处没有单根工作区，还会查找原桌面入口建立的 `~/.mcbtodo/desktop-workspace`。用 `mcbtodo --vault 路径 workspace head` 核对目标根，用 `mcbtodo --vault 路径 workspace use` 保存选择。

**从旧版升级。** 核心 0.12.6 和 Desktop 0.17.2 使用 IPC 13。先停写并核验备份。0.11.0 的正常 SQLite 工作区可直接打开，待审计划要重新查看。更早的库按[升级指南](release-0.12.md#可转换的-sqlite-工作区)决定是否离线转换。

**从空目录试用。** 以下演练隔离 HOME 和配置，保留原库。建库前停用同一 HOME 下的 Daemon。TUI 和 MCP 共用[范围会话和计划](workspace-desk.md)。现已支持[离线备份与换机恢复](migration.md#单根-sqlite-换机演练)。跨设备成员可通过 [TLS 会话](scope-authorization.md#同机跨账号与跨设备)直接访问共享 Scope。工作区仍由服务端独占，客户端不复制数据库。

## 建库和组织工作

从仓库根目录开始。以下代码块按顺序在同一个 Bash 里运行，需要 jq。先编译本次检出的 CLI。请求文件保存在临时目录里，和演示库分开。

```bash
cargo +stable build --locked -p mcbtodo --bin mcbtodo
demo=$(mktemp -d /tmp/tmp.XXXXXXXXXX)
vault="$demo/library"
mcb_workspace() (
    : "${demo:?请先创建演练目录}"
    export HOME="$demo" XDG_CONFIG_HOME="$demo/config"
    export XDG_DATA_HOME="$demo/data" XDG_CACHE_HOME="$demo/cache" XDG_STATE_HOME="$demo/state"
    unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR XDG_RUNTIME_DIR
    "${CARGO_TARGET_DIR:-target}/debug/mcbtodo" --vault "$vault" workspace "$@"
)
printf '演示目录 %s\n' "$demo"
mcb_workspace init 研发
mcb_workspace head
```

`init` 接受新路径或空目录。工作区本身就是根 Scope。初始游标的 `root` 是它的 UUID，`epoch` 标识世代，`seq` 从 0 开始。准备请求时请保留含 `digest` 的完整游标。`.mcb/` 下的声明、数据库、`confirmed` 确认记录和资源库都由程序管理。正常关闭后 `-wal` 与 `-shm` 可能消失。请勿自行修改或单独复制控制文件。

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
- 持管理凭据的用户用 `workspace project ID --from 日期 --through 日期` 调整活动期，两端须一起给出。用 `--clear-active` 或 `--clear-due` 清除对应字段。省略的字段保留原值。日期均为 `YYYY-MM-DD`。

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

## 指派与实际执行

工作在 Scope 中的归属和收录不决定谁来执行。运行 `mcbtodo show 工作UUID --json`，查看 `rows[].item.execution` 的当前指派和历次运行。未指派、未运行的旧记录省略该字段。工作被其他范围收录后，仍在归属范围 `home` 指派、开始、结束和复核。角色不会授予权限。普通 MCP、受限程序查询和工作附件不返回执行历史。[单项通道](mcp-daily.md#allow-run)只提供本人受派工作的最小执行状态和原请求回执。它要求独立的具名非管理会话和固定范围，不能改派、复核或完成工作。

- **成员**使用 `{"member":"用户UUID"}`。执行者、复核人必须有归属范围当前有效的 `write`，旁观者需要 `read`。只有对应账号可以开始、提交自己的执行结果或进行指定的复核。每次写入重新核对身份与授权链。共享计划的 `decide` 权限不能替代工作写入权限。

- **本人**用 `"me"`，绑定给出这次指派的账号。人员名 `{"person":"林"}` 和 Agent 名 `{"agent":"Codex"}` 都是标签，由指派人代记，重名不会关联账号。未指定复核人时由指派人复核。
- **改派**由仍有写入权限的原指派人或管理者操作。运行只能由启动账号结束。若启动者已失去全部有效写入权限，管理者可以记录失败或停止并填写原因，不能代交成功。撤权不改写历史，恢复授权后原账号可继续参与。关闭一张票据与撤销成员权限是两项独立操作。

运行中或待复核的工作不可移回收件箱。运行中保留原归属，待复核时移入其他范围要求复核账号在目的范围有写入权。可以继续调整计划和收录，也可以移出收录。旧库中已经在收件箱的未结工作可先移出收件箱，再核对执行记录。

**先预览，再由当前操作者决定是否提交。** 下面的命令都加前缀 `mcbtodo --scope 范围UUID --prepare`。远端另带 `--require-remote`。用 `whoami` 和 `show 工作UUID --json` 核对登录用户与工作归属。将输出保存在私有文件，检查 `request_id`、`base` 的根、世代、序号和摘要，以及 `actions` 中的角色、工作与运行编号。该文件不携带操作者凭据或负责选择的 Scope。预览不写入，也不会锁定当前授权。

| 操作 | 命令余下部分 | 标准输入 |
| --- | --- | --- |
| 指派人替换全部角色 | `workspace assign 工作UUID 成员UUID [--reviewer 复核人UUID] [--observer 旁观者UUID]` | 无。多个旁观者重复传参 |
| 受派成员开始一轮 | `workspace run start 工作UUID 新运行UUID` | 无。此命令记录开始，不启动外部程序 |
| 本人交回结果 | `workspace run finish 工作UUID 运行UUID success` 或末尾用 `failure` | 非空结果，最多 8192 字节 |
| 中止 | `workspace run stop 工作UUID 运行UUID` | 非空原因，最多 8192 字节 |
| 复核人批准或退回 | `workspace run review 工作UUID 运行UUID approve` 或末尾用 `return` | 反馈最多 4096 字节，退回必填，批准无意见时从 `/dev/null` 读取 |

标准输入为 UTF-8，换行计入上限。超长、含 NUL 或必填项全是空白时拒绝。核对无误后，同一操作者沿用原连接与范围执行 `mcbtodo --scope 范围UUID workspace apply < 请求文件`。远端继续指定 `--require-remote`。提交时服务再次核对当前用户、角色、权限、版本和运行状态。若回复中断，请只查询原 `workspace receipt 请求UUID`。完整示例见[委派与核对](human-led-work.md)。

原生 `workspace apply` 接受以下动作。每次用[完整请求](#怎样组装或重试请求)提交，只组合指派和运行动作，每批最多 24 项，每项工作至多一次。以下示意一项指派。

```json
{"op":"assign","id":"00000000-0000-0000-0000-000000000001","assignment":{"executor":{"agent":"Codex"},"reviewer":"me","observers":[{"person":"林"}]}}
```

- 运行使用 `{"op":"run","update":{…}}`。每个 `update` 提供工作 UUID `item`、运行 UUID `run` 和 `operation`。开始用 `start`，传入与指派匹配的 `executor` 和实际时间 `at`。给每次运行生成新 UUID。实际时间为带时区的 RFC 3339。开始时保存计划时段和指派快照，后续改期不会覆盖它们。不同工作可以并行。
- 同一工作在运行中不可改派，运行中或待复核时不能再次开始。结束用 `finish`，填写 `at`、布尔值 `success` 和非空 `result`。失败会留下记录，成功进入待复核。复核用 `review`，填写布尔值 `approve` 和 `feedback`，退回须填写原因。复核时另存当时指派和账号。工作完成状态需单独更新。
- 主动停止或人工确认进程中断用 `stop`，填写实际停止或人工确认时间 `at` 和非空原因 `reason`。人工确认时请在原因里说明真实停止时间或外部结果是否未知。状态为 `stopped`，原因保存在 `result` 中。停止和失败都不送审，可在工作就绪后发起新一轮。旧记录的 `failed` 状态保持原样。
- 名称、结果（含停止原因）、反馈分别最多 256、8192、4096 个 UTF-8 字节，旁观者最多 16 位。单项的执行记录按紧凑 JSON 编码超过 1 MiB 时，请新建工作继续。该检查只阻止新的开始，已开始的运行仍可结束和复核。既有单次提交 32 MiB、IPC 65 MiB 上限仍适用。
- 数据保存在原生工作项的提交历史里。新版可直接读取未记录执行信息的现有库。写入新字段后，旧核心无法重放这些事件，请同时更新核心和所有接入端。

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
mcb_workspace receipt "$request" > "$demo/retry.json"
cmp "$demo/receipt.json" "$demo/retry.json"
```

`--prepare` 生成待提交请求，业务校验在 `apply` 时完成。这里故意丢弃唯一一次写入的应答。两个新进程分别按 `request_id` 查询回执，`cmp` 成功时没有输出。应看到 `completed` 依次列出写稿和审阅，`events` 中两条事件共用一次提交序号，`unlocked` 只列发布。

## 撤回和核对历史

```bash
commit=$(jq -er '.commit' "$demo/receipt.json")
mcb_workspace undo "$commit"
mcb_workspace receipt "$request" > "$demo/after-undo.json"
cmp "$demo/receipt.json" "$demo/after-undo.json"
mcb_workspace show | jq '{cursor, items, events}'
```

`undo` 接受完成批次的 **提交 ID**。它会追加一次提交和两条重新打开的事件，保留之前的完成事件。若目标工作已有影响撤回的后续修订，或还有已完成的后继依赖它，撤回会失败。当前只支持整批撤回完成操作。

撤回后查询原请求仍会得到当初的成功回执，工作保持待办。用 `head` 或 `show` 看现在的状态。若确实要再次完成，重新生成请求。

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
| 应答中断或进程重启 | 沿用原身份、工作区和作用域，用 `receipt` 查原请求 ID。查不到或不可见都不足以证明失败，不自动重发。核对后若决定手动重交，只能在原世代用 `apply` 提交完全相同的请求。快捷写命令会创建新请求 |
| 工作区正在使用 | 等另一进程释放工作区，再尝试原操作。不要删除目录或锁文件来抢占 |
| 外部 SQLite 检查后 WAL 消失 | 当前格式用 `workspace head` 打开根并核对已知回执。正常检查点可以通过。若提示已确认历史缺失、确认记录损坏或资源校验失败，停写、保留原件，按[恢复流程](migration.md#单根-sqlite-换机演练)在新位置验证备份。0.3.1 旧格式缺少配套 WAL 时不能升级 |
| 从备份恢复后旧游标或计划确认失败 | 用新根重新读取状态和计划。用管理凭据按请求 ID 查询历史回执。旧请求不能在新世代重交，旧会话关闭，普通授权撤销，根管理授权保留 |
| 建库中断 | 先试 `head` 确认根能否打开。若报告遗留的 `.mcb-init`，保留原目录检查，在另一个新路径建库。不要自行重命名暂存目录 |
| 没有实际变更 | 回执中 `commit` 为空，提交序号不前进。原请求可以查回同一决定 |
| 同一请求 ID 的内容不同 | 找回原请求核对。修改业务意图后生成新请求 |
| 尚未提交的请求基于旧游标 | 用 `show` 检查变化并重新准备，避免直接替换旧请求的 `base` |

演示请求可能包含完整正文。实际使用时将完整请求保存在自己能控制的位置，并保留到结果核对完成。完整格式和长期目标见 [Vault 标准](vault-standard.md)。
