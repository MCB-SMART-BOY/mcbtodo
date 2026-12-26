# 按 Scope 授权

本分支使用工作区 IPC 8。客户端、SDK 和核心需要一起升级。Worker 协议保持原版本。命令适用于同一个工作区，远程传输和跨系统账号登录尚未开放。

## 例子：实验室轮值

用工作区所有者身份操作。下面在空的测试工作区里创建两个 Scope。研究组回答“谁能用”，FERRUM 回答“能在哪里用”。所有 ID 都来自服务端返回的 JSON。

```sh
group=$(mcbtodo workspace scope 研究组 | jq -er '.created[0]')
project=$(mcbtodo workspace scope FERRUM | jq -er '.created[0]')
a=$(mcbtodo user add 甲 | jq -er .id)
b=$(mcbtodo user add 乙 | jq -er .id)

mcbtodo team add "$group" "$a"
mcbtodo --scope "$project" grant "$a" --rights read
g=$(mcbtodo --scope "$project" team grant "$group" --rights read,write | jq -er .id)
mcbtodo team list "$group"
mcbtodo team replace "$group" "$a" "$b"
mcbtodo grants
mcbtodo revoke "$g"
```

交接前甲能读写。交接后甲保留个人读取权限，乙获得读写权限。撤销团队授权后，乙失去这条访问路径。甲的个人读取权限仍然有效。实际操作需要对应 User 在 FERRUM 的有效 Session。成员命令不会签发票据。

- `team add TEAM USER` 和 `team remove TEAM USER` 改变直接用户成员。仅工作区所有者可以查看完整名单、改名单、授权给团队。成员变更影响以该组为主体的**全部**授权，包括其他目标 Scope，先用 `grants` 核对。空组可以保留授权，后续加入者会取得这些权利。
- `team replace TEAM FROM TO` 检查 FROM 在组内且 TO 不在组内，原子地换掉这一位成员。其他人和授权 ID 保持原样。旧请求重复执行时，若成员状态已经不符则拒绝。断线后先查名单和审计记录。
- `--scope TARGET` 选择被访问的范围。只授予当前目标直接归属的内容。普通包含、嵌套组、素材收集和跨库引用不会扩大权限。手账需要另授 notes。
- `team grant` 必须含 read。团队可以持有 delegate。委托给个人时需要一条完整授权路径，同一人持有的个人 delegate 和团队 write 不能合并成可转授的 write。
- `team replace` 交接的是这一组所持有的权限。它不会转移工作区 Owner、重写历史签发人、交接私人凭据、改变复核责任或停止已在运行的进程。

## 实现边界

mcbtodo 将 User ID 解释为固定单元素集合，将现有 Scope 的直接 User 成员解释为可编辑集合。两者共用 Admin::Grant、按主体和目标查找的授权索引、有效性检查和撤权路径。集合相同的两个主体仍有独立身份。SDK 的 Grant 和 GrantReview 使用 subject() 返回 GrantSubject。会话与审计保留实际 User。对授权关系的引用仍使用原 Grant ID。

Meros 的集合成员可以是任意对象。mcbtodo 只从受控的名册操作取得授权主体成员。持久化在 SQLite 事务内，重启从决议历史重建反向索引，并逐行核对 roster 和 grants。普通 Collect、Remove 无权编辑名册。没有增加 Meros 类型或另外维护可写的有效权限表。

## 团队委托与重新加入

沿用上面的研究组，当前成员是乙。管理者在项目中给团队签发可委托的权限。乙使用自己在该项目中的票据给甲签发读取权。需要先启动 Daemon，并确认票据保存在工作区外的私有目录。

```sh
g=$(mcbtodo --scope "$project" team grant "$group" --rights read,delegate | jq -er .id)
mcbtodo --scope "$project" session open "$b" --out "$HOME/b-project.ticket"
MCB_SESSION="$HOME/b-project.ticket" mcbtodo grant "$a" --via "$g" --rights read
mcbtodo team remove "$group" "$b"
mcbtodo team add "$group" "$b"
mcbtodo grants
```

乙退出时，同一事务永久撤销所有由乙经这个组直接签出的委托，覆盖该组有授权的每个目标。后代沿父链失效。若甲还拥有之前的个人读取权，他仍能读，查看授权 ID 才能区分具体路径。乙重新入组可再次使用团队当前权限，但须重新签发委托，新授权有新 ID。换设备、关闭一张会话或更换根管理者都不会触发退组。只有根管理者能给团队直接授权和修改名册。

## 多人管理与交接

工作区创建时，首位 User 加入根管理组并绑定本机入口。管理组 ID 从根 ID 和固定名称 `mcbtodo/root-managers` 派生。管理组和普通团队共用名册、变更记录和回执。管理组保留在工作目录之外，不能用普通内容收集或嵌套关系入组。用 `workspace show` 查看 `manager_scope` 和 `local_user`，用 `team list` 查看在册成员。User 持久化只含 id 和 name，用户目录的 owner 字段由名册推导，多人可以同时为真。

管理者权限平等，任一管理者可独立修改管理组、撤销组织授权、签发或关闭管理票据。没有投票或上级管理员。管理组变更须在工作区根执行。以下示例沿用上文的乙，在临时库中运行，需要在线 Daemon。票据保存在库外，交接前请让接任者在其客户端核对身份和根 ID。

```sh
group_id=$(mcbtodo workspace show | jq -er .manager_scope)
from=$(mcbtodo whoami | jq -er .user.id)
ticket="$HOME/b-manager.ticket"
sid=$(mcbtodo session open "$b" --out "$ticket" | jq -er .id)
MCB_SESSION="$ticket" mcbtodo whoami
mcbtodo team add "$group_id" "$b" --session "$sid"
mcbtodo team list "$group_id"
MCB_SESSION="$ticket" mcbtodo whoami
MCB_SESSION="$ticket" mcbtodo team remove "$group_id" "$from"
```

若希望一次性交接，在签发并核对票据后，直接用下列命令替代上面的加入与移除。旧命令 `transfer FROM TO --session ID` 也会提交相同的成员替换，回执统一为 `effect.roster`。

```sh
mcbtodo team replace "$group_id" "$from" "$b" --session "$sid"
```

| 操作 | 提交后的效果 |
|---|---|
| 加入或替换 | 必须选定接收人名下未关闭的根票据。保留这张票据，关闭该用户其余旧会话，其他管理者不受影响 |
| 移出管理组 | 关闭被移出者全部管理会话，解除其本机绑定。重入须另签新票据。本机入口不会自动改指其他人 |
| 关闭票据 | 仅关闭所选会话，保留名册成员资格。可以先用 `session open USER --management --out FILE` 给在册成员补发专用根票据 |
| 移除最后一条入口 | 拒绝该决议。名册中只剩没有可用凭据的成员也会拒绝。若替换带入有效根票据，则可原子完成 |
| 管理者退出 | 代表工作区签发的直接授权及其下游链继续有效，原签发人仍可追溯。其他管理者可以撤销。退出普通团队仍按该团队的委托规则处理 |

每次操作按提交前的身份和当前名册复核。有效路径是明确绑定的本机成员，或在册成员名下未关闭的根票据。数据库不能确认票据文件是否仍在、是否由接收人独占，或服务当前能否联网。切断最后一个已验证入口前，先用新票据实际登录。工作区内的管理变更不改变系统账号、文件所有权和服务进程。持有票据副本的人仍能使用该票据，当前仅适用于互信环境。

## 备份恢复

离线恢复保留备份时的管理名册，关闭所有旧会话并撤销旧授权。默认延续备份中的本机绑定。如无绑定且仅有一位管理者，则绑定该用户。无本机绑定且有多位管理者时，必须显式选择一名在册管理者，服务不会按排序挑选。可用 `mcbtodo restore BACKUP NEW_ROOT --manager USER_ID` 指定。恢复后用本机入口为其余管理者重发票据。单纯验证备份不会发布新库或修改源库。

## 旧工作区转换

在支持离线升级的平台上，停掉旧服务并保留已核验的备份。使用本分支核心执行 `mcbtodo upgrade SOURCE NEW_ROOT`，目标必须是新目录。转换会核对旧格式、历史链、确认记录和所需文件，在副本中重建表和校验链。转换从早期 users.owner 或第二阶段的单成员管理组恢复管理成员。旧 transfer 历史先按原契约校验，再转为同一管理组的成员替换，保留实际操作人和请求 ID。个人授权与第一阶段的团队名册和授权保留原始主体和 ID。按现有恢复约定，**新世代关闭所有旧会话并撤销所有旧授权**。不要用此路径完成在线交接。

核对新根、用户、任务、授权历史和附件。以新根所有者身份复核后重新授权、签发独立票据，再切换服务。失败时保留源目录和原版本，禁止双写。旧版 IPC 5、6、7 的独立桌面程序不能直接接入本分支。
