# 按 Scope 授权

本版使用工作区 [IPC 13](release-0.12.md#先核对程序)。客户端、SDK 和核心需要一起升级。客户端和服务端在读取业务请求及响应之前都校验协议和工作区能力标识。两端 `--build-info` 必须同时给出 `workspace_ipc` 为 13 且 `workspace_contract` 为 `segments-v2.plan-set-v2.vault-v1.errors-v1`，不支持回退到IPC 12 或更早版本。Worker 协议保持原版本。Linux 单根 SQLite 服务默认只开放本机套接字。需要同机跨账号或跨设备访问时，显式启用 TLS。两种连接共用工作区命令、会话校验、授权图和写入回执。

## 例子：实验室轮值

用管理凭据操作。下面在空的测试工作区里创建两个 Scope。研究组回答“谁能用”，FERRUM 回答“能在哪里用”。所有 ID 都来自服务端返回的 JSON。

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

- `team add TEAM USER` 和 `team remove TEAM USER` 改变直接用户成员。仅管理者可以查看完整名单、改名单、授权给团队。成员变更影响以该组为主体的**全部**授权，包括其他目标 Scope，先用 `grants` 核对。空组可以保留授权，后续加入者会取得这些权利。
- `team replace TEAM FROM TO` 检查 FROM 在组内且 TO 不在组内，原子地换掉这一位成员。其他人和授权 ID 保持原样。旧请求重复执行时，若成员状态已经不符则拒绝。断线后先查名单和审计记录。
- `--scope TARGET` 选择被访问的范围。只授予当前目标直接归属的内容。普通包含、嵌套组、素材收集和跨库引用不会扩大权限。手账需要另授 notes。
- 普通工作授权必须含 read。团队可以持有 delegate。委托给个人时需要一条完整授权路径，同一人持有的个人 delegate 和团队 write 不能合并成可转授的 write。
- `team replace` 交接的是这一组所持有的权限。如果团队持有根管理权，替换也会改变管理资格。历史签发人、私人凭据、复核责任和已在运行的进程不会转移。

## 同机跨账号与跨设备

老师在自己的 Linux 账号下运行服务。学生使用自己的账号和票据。双方不共享 HOME、数据库、服务私钥或本机管理凭据。下面用上文的 `project` 和 `a`，甲交接之后只保留个人读权。

| 连接 | 客户端凭据 | 工作区定位 |
| --- | --- | --- |
| 本机 Unix 套接字 | 校验 `SameUser`，再用本机私有凭据或本地会话票据 | 规范化路径，交互会话再固定根 ID 和世代 |
| 同机不同账号 | 回环 TLS，用远程会话票据 | 服务端选定的库，票据固定根 ID 和世代 |
| 不同设备 | 网络 TLS，使用同样的票据 | 同上。客户端无需存在服务端路径 |

**服务端。** 准备一个用于签发的可信 CA 证书、包含目标 IP 地址 SAN 的服务器证书链和私钥。示例中的证书文件均为 PEM。将私钥保存在服务账号的私有目录中，属主为该账号、权限 0600，不能有其他硬链接。仅供同机账号访问时绑定回环地址。命令以前台方式运行，需要为已有工作区启动唯一的服务进程。

```sh
mcbtodo serve --listen 127.0.0.1:4071 \
  --tls-cert "$HOME/tls/server.pem" --tls-key "$HOME/tls/server.key"
```

**签发。** 老师在同一工作区的另一终端签发会话。下例的 `--ca` 只接受单个公开 CA 证书，不能传私钥或混合文件。`--out` 选择工作区之外尚不存在的文件。跨设备时，把两条命令的地址换成接收端可达、证书包含的服务 IP 和端口。可以同时监听多个接口，但签发时必须用具体地址。

```sh
mcbtodo --scope "$project" session open "$a" \
  --connect 127.0.0.1:4071 --ca "$HOME/tls/ca.pem" \
  --out "$HOME/student.session"
```

通过双方信任的保密渠道把文件交给学生，接收后由该系统账号私有保存。**持有文件即可使用会话**，系统用户名与 IP 不代表 mcbtodo User。同一人的多台设备应分别签发，丢失后可单独关闭。记录签发结果里的会话 ID，必要时由管理者运行 `mcbtodo session close SESSION_ID`。管理票据另需根授权与 `--management`。服务端重新核对当前管理路径。

**接收端。** 无需启动自己的服务或建立本地库。先核对身份与范围，再执行操作。

```sh
chmod 600 "$HOME/student.session"
MCB_SESSION="$HOME/student.session" mcbtodo --require-remote whoami
MCB_SESSION="$HOME/student.session" mcbtodo --require-remote next --json
```

在配套的桌面版中，接收者可以运行 `mcbtodo-desktop --remote "$HOME/student.session"`，也可以在首次启动页或工作台顶栏「…」选择「在新窗口连接远程工作区…」。直接设置 `MCB_SESSION` 时，桌面会按文件类型区分本机和远程会话。两种入口只能选一种。远程窗口不更改本机默认库。悬停在左上角「远程」核对成员、服务地址、工作区、世代和范围。连接中断或失去读权时内容隐藏，按 `F5` 只核对原连接。换票请另开新窗口。

在必须访问服务器的 CLI 和 MCP 命令上逐条使用 `--require-remote`，保持 `MCB_SESSION` 指向原远端会话。未带票据、本机票据或与 `--vault` 混用时会停止，避免误操作本机库。粘贴后续命令前也要核对账号、范围、根和世代。

远程票据包含目标 IP、端口和信任锚，不与显式 `--vault` 混用。地址不可达、证书校验失败、会话关闭或世代变化都会终止本次请求，不会改用本地工作区。写入后未收到确定答复时保留完整请求和原会话，按[原回执](workspace-root.md)核对。远端错误保留决定、请求号及错误码，不返回服务端内部诊断。

当前只开放工作区协议。程序不会代传票据、同步副本或提供系统账号的远程 Shell。客户端与服务端都需要正确的系统时间。详见[十机发布团队](scope-testing.md#十机发布团队)。

## 实现边界

mcbtodo 将 User ID 解释为固定单元素集合，将现有 Scope 的直接 User 成员解释为可编辑集合。两者共用 Admin::Grant、按主体和目标查找的授权索引、有效性检查和撤权路径。集合相同的两个主体仍有独立身份。SDK 的 Grant 和 GrantReview 使用 subject() 返回 GrantSubject。会话与审计保留实际 User。对授权关系的引用仍使用原 Grant ID。

Meros 的集合成员可以是任意对象。mcbtodo 只从受控的名册操作取得授权主体成员。持久化在 SQLite 事务内，重启从决议历史重建反向索引，并逐行核对 roster 和 grants。普通 Collect、Remove 无权编辑名册。没有增加 Meros 类型或另外维护可写的有效权限表。

退组、替换成员和备份恢复引起的隐式撤销由领域层计算一次。提交计划携带这次需要标记撤销的授权 ID，SQLite 和常驻内存按同一份清单更新。历史只记录原操作，重放时从当时的事实重新推导清单。按主体和目标建立的索引只保留自身未被撤销的授权，查询时还要检查整条父链。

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

管理者由根 Scope 上仍然有效的 `manage` 授权推导。个人可以直接持有，团队的直接 User 成员也可以持有。同一个人能同时通过多个团队和个人授权获得管理资格。初始化给首位 User 签发一条可撤销的个人根授权，并将本机入口绑定到该 User。根下没有预留管理组。任何普通 Scope 都可以作为被授权团队，空团队本身无法登录。

`user list` 的 `owner` 表示该用户有管理资格。`whoami` 的 `user.owner` 表示当前请求能使用管理权。两者可以不同。普通票据签发给管理者时也只使用该票据绑定范围内的普通授权。它不会自动获得管理权，也不能用管理授权上的 `delegate`。只有仍有效的本机绑定或另行签发的管理票据才能使用当前的管理路径。普通票据的范围和模式不会随入组或授权改变。普通会话查询回执、重试原请求或撤回直接变更时，还要匹配原会话，不能用同一用户的另一张票据代办。

### 从个人管理切换到团队管理

沿用前面的实验室工作区，在根范围操作。先核对 `grants` 和 `team list`。下例假定最初的个人授权仍在，研究组中只有乙。管理票据放在工作区外的私有目录，具名登录需要运行 Daemon。

```sh
me=$(mcbtodo whoami | jq -er .user.id)
initial=$(mcbtodo grants | jq -er --arg me "$me" '
  .[] | select(.user == $me and .revoked == false and .rights == ["manage"]) | .id')
team_path=$(mcbtodo team grant "$group" --rights manage,delegate | jq -er .id)
mcbtodo session open "$b" --out "$HOME/b-ordinary.ticket"
mcbtodo session open "$b" --management --out "$HOME/b-admin.ticket"
MCB_SESSION="$HOME/b-ordinary.ticket" mcbtodo whoami
MCB_SESSION="$HOME/b-admin.ticket" mcbtodo whoami
```

在接任端核对管理票据返回的工作区根 ID、User 和 `user.owner == true`。交接前可先给甲签发一条依赖团队的管理委托。下面的最后一条命令会解除示例中原管理者的本机绑定，后续操作要用管理票据。

```sh
MCB_SESSION="$HOME/b-admin.ticket" mcbtodo grant "$a" --rights manage --via "$team_path"
MCB_SESSION="$HOME/b-admin.ticket" mcbtodo session open "$a" --management --out "$HOME/a-admin.ticket"
mcbtodo revoke "$initial"
```

现在乙和甲都有管理票据，但两人依赖同一条团队授权。撤销它或单独移出乙会切断所有入口，工作区拒绝提交。用乙的管理票据执行 `team replace "$group" "$b" "$a"` 则可以交接。乙签给甲的委托失效，同时甲成为团队的直接成员，甲原有的管理票据仍有可用路径。若甲原来只有普通票据，替换会被拒绝。可以先将甲加入团队，另发并核对管理票据，再移出乙。

### 交接时哪些权限会跟着走

以[十机团队交接](scope-testing.md#验收顺序)为例。副管理者同时在根管理团队 `Deputies` 和项目值班团队 `Duty` 中。接任根管理和接任值班可以是两个人。

| 操作 | 保持不变 | 随交接改变 |
| --- | --- | --- |
| 将 `Deputies` 的席位从副管理者换给审核员 | 团队根授权的 ID，审核员已经取得且仍有有效管理路径的票据 | 副管理者失去最后一条管理路径，管理票据关闭。经该席位签给审核员的委托失效，审核员改由团队直接覆盖 |
| 将 `Duty` 的席位从副管理者换给审批员 | 团队对发布和课程两个 Scope 的授权 ID，双方各自的普通票据 | 两个 Scope 上的值班权同时换人。离任者保留独立的起草权限，接任者使用自己的票据 |
| 创始人继续托管工作区 | 系统账号、服务和数据库位置，以管理身份独立发给创始人的项目授权 | 解除本机管理绑定后，重启服务仍须用适当的会话访问工作区 |

同一工作区内，共用一个团队的授权可以通过一次成员替换同步交接。分属不同团队或不同工作区的授权要各自提交。历史操作始终记在原 User 和会话下。接替岗位不会自动改写任务的执行人、复核人或历史回执。

### 撤权规则

| 操作 | 提交后的结果 |
|---|---|
| 只撤销个人或某个团队的授权 | 同一人仍有其他有效管理路径时，原管理票据和本机绑定继续有效。下一次操作记载实际使用的授权 ID |
| 通过 `--via` 委托 | 父授权须有 `manage,delegate`。子授权依赖指定父链。撤销父授权或签发人退出该团队会切断下游，重新加入不恢复旧委托 |
| 用管理凭据直接授权 | 代表工作区独立签发，`parent` 为空。审计保留实际用户、会话和当时的管理授权 ID。签发人退出后，独立授权继续有效 |
| 某人失去全部管理路径 | 在同一事务关闭其管理票据、解除其本机绑定。以后重新取得资格需要新凭据。普通会话仍按普通授权判断 |
| 关闭票据、撤权、移出或替换成员 | 按整次变更完成后的有效路径和可用凭据共同检查。无法留下至少一个入口时，整次操作失败，游标和原权限不变 |

`manage` 只授予工作区根，可单独使用或与 `delegate` 同时使用。读写、笔记、工具、计划等普通权限另行授予。集齐普通权限也不会得到管理资格。管理者使用管理凭据时拥有完整管理能力，可以独立授权。若只希望某人有限度地转授权，请授予相应的普通权限与 `delegate`。管理委托的父链仅约束显式依赖它的授权。

服务在处理排队请求时重查凭据和路径。可用性依据是库中仍有效的绑定和票据记录。数据库无法确认文件是否遗失、是否由接收人独占或服务是否在线。交接前请实际登录核对。本地套接字要求同一操作系统账号。管理权变更不会改变服务进程身份或文件所有权。

## 备份恢复

恢复保留备份时的管理授权、父链和名册，关闭全部旧会话，撤销普通授权。优先沿用原本机绑定。无绑定且仅有一位有效管理者时，选择该用户。无绑定且有多位管理者时，需用 `mcbtodo restore BACKUP NEW_ROOT --manager USER_ID` 指定。一个人有多条路径仍只算一人。若备份之后发生过撤权，请在重发管理票据前核对名单并补做变更。验证备份不会发布新库或修改源库。

## 旧工作区转换

停止旧服务并保留完整备份。在支持离线升级的平台上执行 `mcbtodo upgrade SOURCE NEW_ROOT`，目标必须为新目录。需要指定本机接管人时追加 `--manager USER_ID`。转换器核对旧契约和历史，在副本上重建表与校验链。新世代会关闭旧会话并撤销普通授权。

- 早期个人或团队版的初始管理者获得个人根授权。
- 第二、三阶段的原管理组转换为根下的普通 Scope，名称为 `Imported managers`，保留团队 ID 和历史成员变更。该团队的根授权可以像其他授权一样撤销。旧票据选择只用于重放当时已发生的交接，当前的成员操作不接受票据参数。旧的 `transfer` 命令已移除，交接使用根授权的增撤或团队成员操作。

用 `workspace show`、`user list`、`grants` 和 `session list` 核对绑定、权限和旧票据状态，同时检查任务、历史与附件。验证后再切换服务并签发新票据。失败时保留原目录和旧程序，避免两处同时写入。旧客户端需同步升级到 IPC 13 并核对契约。
