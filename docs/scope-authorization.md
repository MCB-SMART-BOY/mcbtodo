# 按 Scope 授权

本分支使用工作区 IPC 7。客户端、SDK 和核心需要一起升级。Worker 协议保持原版本。命令适用于同一个工作区，远程传输和跨系统账号登录尚未开放。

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

## 工作区管理权交接

工作区创建时，首位 User 加入受保护的单成员 Scope。其 ID 从根 ID 和固定名称 `mcbtodo/root-managers` 派生，独立于工作目录及普通团队。可在 `workspace show` 的 `managers` 中查看，用 `team list` 读取名单。成员只允许通过 `transfer` 原子替换。持久化的 User 只含 id、name。身份和用户目录响应中的 owner 由当前名单计算。

在临时工作区中，以当前管理者身份为接任者乙签发一张专用根票据。交接前用该票据核对所在根和接收账号，确认接收人能访问运行中的服务。下面的操作会停用原管理凭据并关闭乙的其他会话，包括上面的项目票据。

```sh
from=$(mcbtodo whoami | jq -er .user.id)
ticket="$HOME/b-manager.ticket"
sid=$(mcbtodo session open "$b" --out "$ticket" | jq -er .id)
MCB_SESSION="$ticket" mcbtodo whoami
mcbtodo transfer "$from" "$b" --session "$sid"
MCB_SESSION="$ticket" mcbtodo whoami
MCB_SESSION="$ticket" mcbtodo grants
```

服务检查发起人、原成员、接任者、会话归属、根范围和关闭状态。提交后管理者必须用选定票据重新连接，即使后来又交回创世账号，本机凭据也不会自动恢复。当前管理票据不能直接关闭。交接不会重签、撤销或改写历史授权，原签发人仍可追溯，新管理者能撤销这些授权。回执丢失时先用目标票据核对身份及审计记录。

这是工作区内的权限变更。底层系统账号、文件所有权和服务进程保持原样。票据是持有者凭据，所有副本都能使用，签发者可能保留副本。当前只适用于互信环境。丢失唯一管理票据时，可用可信备份离线恢复到新目录。新世代保留备份中的管理成员并重新绑定本机管理凭据，旧会话和授权全部失效。

## 旧工作区转换

在支持离线升级的平台上，停掉旧服务并保留已核验的备份。使用本分支核心执行 `mcbtodo upgrade SOURCE NEW_ROOT`，目标必须是新目录。转换会核对旧格式、历史链、确认记录和所需文件，在副本中重建表和校验链。转换从旧 users.owner 提取唯一管理成员，核对创世历史。个人授权与第一阶段的团队名册和授权保留原始主体和 ID。按现有恢复约定，**新世代关闭所有旧会话并撤销所有旧授权**。不要用此路径完成在线交接。

核对新根、用户、任务、授权历史和附件。以新根所有者身份复核后重新授权、签发独立票据，再切换服务。失败时保留源目录和原版本，禁止双写。旧版 IPC 5、6 的独立桌面程序不能直接接入本分支。
