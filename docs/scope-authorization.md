# 按 Scope 授权

本分支使用工作区 IPC 6。客户端、SDK 和核心需要一起升级。Worker 协议保持原版本。命令适用于同一个工作区，远程传输和跨系统账号登录尚未开放。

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
- `team grant` 必须含 read。团队暂不接受 delegate。个人委托仍需一条完整授权路径，同一人持有的个人 delegate 和团队 write 不能合并成可转授的 write。
- `team replace` 交接的是这一组所持有的权限。它不会转移工作区 Owner、重写历史签发人、交接私人凭据、改变复核责任或停止已在运行的进程。

## 实现边界

mcbtodo 将 User ID 解释为固定单元素集合，将现有 Scope 的直接 User 成员解释为可编辑集合。两者共用 Admin::Grant、按主体和目标查找的授权索引、有效性检查和撤权路径。集合相同的两个主体仍有独立身份。SDK 的 Grant 和 GrantReview 使用 subject() 返回 GrantSubject。会话与审计保留实际 User。对授权关系的引用仍使用原 Grant ID。

Meros 的集合成员可以是任意对象。mcbtodo 只从受控的名册操作取得授权主体成员。持久化在 SQLite 事务内，重启从决议历史重建反向索引，并逐行核对 roster 和 grants。普通 Collect、Remove 无权编辑名册。没有增加 Meros 类型或另外维护可写的有效权限表。

根管理交接仍需单独处理。当前 Owner 由创世记录产生，本机 Owner 凭据会解析到当前所有者。切换根管理人之前需要明确凭据绑定和恢复路径，同时将历史签发资格从当前持有者判断中分开。普通成员变更不能执行此操作。

## 旧工作区转换

在支持离线升级的平台上，停掉旧服务并保留已核验的备份。使用本分支核心执行 `mcbtodo upgrade SOURCE NEW_ROOT`，目标必须是新目录。转换会核对旧格式、历史链、确认记录和所需文件，在副本中重建表和校验链。旧版个人授权保留原始主体和 ID。按现有恢复约定，**新世代关闭所有旧会话并撤销所有旧授权**。不要用此路径完成在线交接。

核对新根、用户、任务、授权历史和附件。以新根所有者身份复核后重新授权、签发独立票据，再切换服务。失败时保留源目录和原版本，禁止双写。旧版 IPC 5 的独立桌面程序不能直接接入本分支。
