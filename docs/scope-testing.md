# Scope 授权与协作验收

以单根 SQLite 工作区为准。授权规则见[按 Scope 授权](scope-authorization.md)和[会话权限表](scope-shell.md#授权与撤权)。测试先确认当前会话对应的 User 和 Scope，再实际执行操作。提交后换一名 User 复查可见结果，最后重启服务核对持久化的决定。

## 十机发布团队

在 ARM64 Linux 主机上进入仓库根目录，单独运行下列命令。默认构建当前检出的 release 程序，也可用 `--bin-dir` 指定已有的可信二进制目录。

```sh
cargo xtask smoke cluster
```

[启动器](../xtask/src/cluster.rs)同时运行 10 台 QEMU 虚拟机。VM 0 到 9 各运行一个非特权账号，UID 为 1000 到 1009。VM 0 另有 UID 2000。11 个账号各有私有 HOME、单根 SQLite 工作区和常驻服务。发布服务器 A 在 VM 0，质检服务器 B 在 VM 5。B 的管理者也以普通成员身份参与 A 的项目。[实测记录](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/scope-cluster/report.md)列出了运行环境和核对结果。

### 会话与连接

[协作用例](../xtask/src/journeys/crew.rs)先在宿主临时目录用真实 CLI 建立 A、B 的工作区、User、团队和初始授权。两台服务器各有独立的临时 CA 和服务器证书。通过 `session open --connect … --ca … --out …` 把会话文件离线写入接收者的 HOME。每份镜像只追加该机账号的目录，A、B 的 TLS 私钥仅放在各自服务账号下，CA 私钥留在宿主。

- **跨机。** VM 1 到 9 分别直连 A。VM 4、6、7、8 还各有一条直连 B 的链路。13 对匿名套接字连接虚拟网卡，宿主不开放端口，也不向客体挂载工作区。成员从自己的 CLI 直接向目标常驻服务发送 TLS 请求。四名同时访问 A、B 的成员在两边执行 `whoami`，应得到各自的根、Scope 和不同的 User ID。
- **同机跨账号。** UID 2000 用自己的会话访问 UID 1000 的 `127.0.0.1:4071`。用 B 的 CA 验证 A 时，`whoami` 必须报告证书错误且标准输出为空。换用正确的课程票据，读取结果只有 `Thesis`。撤销课程读权后，原会话的权利集合为空，`next` 被拒。该账号仍可使用发布项目票据完成签核。两种连接都由 TLS 验证服务器，由目标工作区验证会话。各自的本地套接字仍要求 `SameUser`。

### 分工与权限

A 的 `Crew` 包含十名项目成员，在 `Shipping` 统一获得 `read`。下表列出额外授权和需要核对的操作。工作分工由测试安排，`write` 覆盖目标 Scope 内的工作项。

| VM / UID | 角色 | 授权与操作 |
| --- | --- | --- |
| 0 / 1000 | 发布服务器 A | 创始人撤销初始根授权，仍负责重启 A，用普通项目票据签署 `Cutover` 和 `Resume` |
| 1 / 1001 | 计划员 | 获得 `read,draft` 后起草计划，持有证明也不能批准 |
| 2 / 1002 | 审批员 | 最初仅有发布读权和审批权。接管 `Duty` 后分别在两个 Scope 完成后续工作 |
| 3 / 1003 | 组长 | 经 `Leads` 获得 `read,write,delegate`，委托构建员，重新入组后完成 `Release` |
| 4 / 1004 | 构建员 | 在 A 向打包员再委托，完成 `Build`、`Verify`、`Archive`。在 B 以独立的 `read,write` 完成 `Report`、`Confirm` |
| 5 / 1005 | 质检服务器 B | 本地管理 `Evidence`，完成 `Prepared`、`Accepted` 并撤回构建员在 B 的授权。在 A 以 `read,write` 完成 `Check` |
| 6 / 1006 | 后备组长 | 经 `Leads` 独立委托打包员，完成 A 的 `Review`，在 B 以 `read,write` 完成 `Retain` |
| 7 / 1007 | 审核员 | 先完成 B 的 `Audit` 和 A 的 `Inspect`，再接管 A 的根管理权并交接值班岗位 |
| 8 / 1008 | 打包员 | 在 B 只读。在 A 经后备组长的委托完成 `Pack`，接替其团队席位后完成 `Publish` |
| 9 / 1009 | 副管理者 | 经 `Deputies` 取得根的 `manage,delegate`。经 `Duty` 获得两个 Scope 的读写权，另有独立的发布起草权 |
| 0 / 2000 | 同机学生 | 在 A 对 `Seminar` 只有 `read`。课程撤权后，在 `Shipping` 以 `read,write` 完成 `Signoff` |

### 验收顺序

1. **区分计划与执行。** A 确认打包员已有两条独立委托后，才给计划员起草权。审批员核对全部选中行、依赖和问题列表。计划员越权批准和审批员直接执行都应被拒。
2. **区分过期请求与原样重试。** `Build`、`Check` 共同解锁 `Verify`。质检员先准备请求，在 B 完成 `Prepared` 通知构建员先提交。质检员的旧请求必须因游标过期而失败，重新读取后使用新游标和新请求号完成。A 重启后游标不变，再给构建员 `read,notes`。构建员丢弃了首次结果，此时用原会话重交原请求，返回值须等于按请求号查询的回执，授权依据仍为原委托，最新游标不前进。
3. **区分退组、重入和替换。** 副管理者移除组长后，构建员只剩 `read,notes`，不能完成 `Pack`。打包员仍可沿后备组长的路径完成它。组长重新加入后构建员仍不能完成 `Review`，须重新委托才能归档。新委托 ID 与原委托不同。打包员替换后备组长后，发布回执应使用团队授权，后备组长在 A 只剩读权。
4. **分开检查两个根。** 构建员在 A 失去写权期间仍可在 B 交报告。B 撤销授权后，该成员在 B 的权利为空，`next` 被拒。构建员仍可凭 A 的新委托完成归档。B 按顺序核对六次完成事件，逐项确认任务、User、会话和 CLI 来源。远程写入还须与授权 ID 和 Scope 对应。
5. **同机撤权。** 在 `Signoff` 就绪时，教师从 A 撤销学生的课程授权。学生复查课程列表被拒后，才在发布项目中签核。
6. **交出创始人的根权限。** 审核员在 VM 7 用独立的临时根授权验证管理票据，普通票据仍无权查审计。副管理者在 VM 9 给创始人单独授予发布读写权，并经 `Deputies` 向审核员委托管理权。创始人依次撤掉审核员的临时授权和自己的初始授权。服务账号此时无法用本机凭据登录。它重启 A 后仍不能管理，只能用原有普通项目票据完成 `Cutover`。
7. **两张票据共用一条路径。** 现在 VM 9 是 `Deputies` 的唯一成员，VM 7 依赖 VM 9 的委托。VM 9 依次尝试撤掉团队根授权、将自己移出团队、将席位替换给只持普通票据的 VM 2。三次都须被拒，且每次游标不变。随后将席位直接替换给 VM 7，游标只推进一次。旧委托失效，原团队授权 ID 不变，VM 7 的同一张管理票据继续可用。关闭 VM 7 唯一管理票据、重复执行同一条换人命令也必须被拒。被拒的操作均不推进游标。
8. **分开交接管理权和值班权。** VM 9 的管理票据已关闭，仍能用 `Duty` 在 `Shipping` 完成 `Finish`。VM 7 再执行一次 `team replace`，把 `Duty` 从 VM 9 交给 VM 2，`Shipping` 和 `Seminar` 两处的写权随同一次提交转移。VM 9 失去课程访问权，在发布项目保留独立读权和起草权。它可以查原回执，原样重试写入仍须被拒，游标不变。
9. **用真实工作验收。** VM 9 提交后续计划。VM 2 用原有审批权通过计划，再分别凭两条原团队授权完成发布项目的 `Followup` 和课程的 `ArchiveNotes`。
10. **交接后重启。** VM 7 创建 `Resume`。服务账号再次重启 A 后完成这项工作。接任者使用原管理票据[复查交接结果](../xtask/src/journeys/crew/transfer.rs)，核对两次换人、四次计划决策和 15 次有序完成的操作者及会话，并比对受保护的 `Private` 与 `Thesis`。`Cutover`、`Resume` 都必须引用 VM 9 以管理身份独立签发的同一条项目授权。VM 9 失去管理权不撤销这条独立授权。核对后给创始人增加普通笔记权限，本机管理绑定仍保持解除。九个非服务器账号还要在各自的根完成一项私人工作。

### 补充场景

- **同一团队跨两个项目换人。** [应用测试](../crates/application/src/workspace/tests/access/management.rs)中，Alice 和 Dana 同属一个团队。Alice 向 Carol 委托两个项目的读权，Dana 也向 Carol 委托第二个项目的读权。Bob 替换 Alice 后同时接手两个项目。Alice 只保留第一个项目的个人读权。Carol 在第二个项目仍可读，依据只剩 Dana 的委托。核对热状态、重新打开、Alice 再入组和第二次重开，旧委托均不能复活。
- **审批后再交还岗位。** [常驻服务 CLI 测试](../apps/mcbtodo/tests/daemon_workspace_root.rs)中，Alice 查阅计划后把审批席位交给 Bob，Bob 批准后交还 Alice，由 Alice 撤回。每次只换名册且计划及相关事实未变，两位查看者取得相同证明。旧持有人在决议前后操作都被拒。新持有人重复提交不新增审计。两次决议沿用同一团队授权，实际 User 和会话随岗位变化。单跑可筛选 `cli_plan_approval_and_undo_follow_the_current_team_member`。
- **撤权和写入同时排队。** [常驻队列测试](../crates/application/src/workspace/tests/access/admission.rs)让写入和撤权在相同的初始状态下入队，逐一固定出队顺序。写入先执行，撤权后仍可凭独立读权查询原回执，重复写入会被拒。撤权先执行，原请求返回 `PermissionDenied`，没有成功回执。重新打开数据库并核对完整快照，唯一变化应为撤权及其游标。

### 复验与边界

- 宿主需要 `qemu-system-aarch64`、`/usr/bin/ip`、`openssl`、`strip`、`ldd`、`find`、`cpio` 和 `gzip`。每机分配 1 个虚拟 CPU 和 768 MiB 内存，共 7.5 GiB，另需模拟器、构建和临时镜像空间。使用 TCG，无需 KVM。
- 默认内核为 `/usr/lib/modules/$(uname -r)/vmlinuz`，可用 `MCB_CLUSTER_KERNEL` 指定。需要内置 ARM64 QEMU virt 平台、串口、virtio-mmio、virtio-net、IPv4、gzip initramfs、devtmpfs、procfs 和 sysfs 支持。精简内核可能没有实时时钟，启动时由客体按宿主提供的 Unix 时间校时，TLS 仍校验证书有效期。
- 按虚拟机查看日志。每机须有一个 `BOOT` 和 `CREW_EXIT=0`，每个账号须有一条 `WORKSPACE`。启动器核对 10 个内核启动 ID 互异、11 个工作区根 ID 互异。任一客体失败、提前退出或整组等待超过 360 秒，命令失败。
- 演练覆盖原生 CLI 与常驻服务间的 TLS 交互。会话预置不检验线上邀请或票据传递。重试用例主动丢弃客户端结果，未在传输中强制断网。A、B 各自维护独立的根，未检验数据库复制、故障切主、外部编译或制品发布。离线[换机恢复](migration.md#单根-sqlite-换机演练)另验新世代接管。

## 已自动化的检查

| 场景与测试入口 | 通过条件 |
| --- | --- |
| [权限集合](../crates/domain/src/workspace/tests/management.rs) | 用允许的操作独立构造预期集合。八种权利的 256 个子集分别在根和非根检验。普通授权必须含 `read` 且不含 `manage`，根另允许 `manage` 和 `manage,delegate`。逐组比对，根允许 66 组，非根允许 64 组。 |
| [会话与入口](../crates/application/src/workspace/tests/access/admission.rs) | 已签发但尚无授权的会话能查自己的身份，读工作区返回 `PermissionDenied`。关闭会话后身份查询返回 `Authentication`。 |
| [个人和团队授权](../crates/application/src/workspace/tests/access.rs) | 直接成员取得团队授权，嵌套、收录和跨范围引用不扩大普通会话可见性。工作移出后复查列表、计划与关联对象。读取说明另需 `notes`。回执保留实际 User、会话及授权依据。 |
| [委托深度](../crates/application/src/workspace/tests/access/management.rs) | 直接授权算第 1 层。第 32 层成功，第 33 层返回 `InvalidRequest`，拒绝前后及重开后的快照一致。撤销首条授权后，链末失权，另行授予的独立读取路径仍可用。 |
| [退组与重入](../crates/application/src/workspace/tests/access.rs) | 甲经团队委托乙，乙再委托丙。甲退出再加入，团队授权重新覆盖甲，旧委托及后代仍失效。新委托取得新 ID，乙的独立授权和经其他有效路径签发的授权保留。 |
| [根管理交接](../crates/application/src/workspace/tests/access/management.rs) | 按整次变更后的状态判断。至少一位仍获根管理授权的 User 持有本机绑定或有效管理票据。两张票据共用同一祖先时，撤销祖先可能切断两条路径。替换成员后接任者有直接覆盖且已有管理票据时可交接。普通票据始终不升级。管理者直接签发的独立授权在本人退出后仍然有效。 |
| [热更新与重建](../crates/domain/src/workspace/tests/management.rs) | 在三人管理链上组合独立授权、管理票据与六种变更，核对谁仍能管理。另反复入组、委托、退组，比较热更新与从事实重建得到的 `by_subject`、`teams`，确保旧委托不残留在索引中。 |
| [写入与回执](../crates/application/src/workspace/tests/access/admission.rs) | 同一普通会话经 `Daily`、`Work`、`Apply` 重交同一请求，核对原回执、可见解锁项和游标。同一 User 的另一普通会话读该回执返回 `ReceiptUnavailable`。原会话保留读权、失去写权后可查回执，不能重交写入。 |
| [计划修订](../crates/application/src/workspace/tests.rs) 与[决策权限](../crates/application/src/workspace/tests/access/plan_proof.rs) | 增删依赖时任一端改名又改回，旧证明失效。采纳前可重新审阅，采纳后即使刷新也不能据此撤回。重开工作区后复验。若只撤销 `decide`，即使差异未变也要拒绝。另行补授后可凭原证明提交。 |
| [提交中断](../crates/storage-sqlite/src/workspace/tests.rs) 与[换机恢复](../apps/mcbtodo/tests/workspace_root/transfer.rs) | 在 SQLite 提交前后分别中断撤权和交接，重开核对生效路径与凭据。恢复到新根目录时保留管理授权、关闭旧会话、撤销普通授权。旧世代请求被拒绝，保留的计划须重新审阅。 |

区分两种权限组合。日常批量确认可以分别依据有效的 `write` 和 `decide`。再委托必须由 `--via` 指向的一条同范围授权同时提供 `delegate` 和所有拟授予的权利。单看 `whoami` 的权利列表无法判定这两种操作能否成功。

## 如何复验

从仓库根目录运行。下列 Linux 用例使用临时工作区。进程测试需要可用的 Unix 套接字。

```sh
cargo xtask quick
cargo test --locked -p mcbtodo --test workspace_root transfer::
cargo test --locked -p mcbtodo --test daemon_workspace_root
cargo test --locked -p mcbtodo-application --lib workspace::tests::access::
cargo xtask smoke shell
cargo xtask smoke resident
cargo xtask smoke mcp
```

[`quick`](../xtask/src/engineering.rs) 在 Unix 上包含领域、应用和存储的 `workspace::` 单元测试。单独定位权限集合或委托深度时，可用函数名过滤。检查输出确实执行了目标测试。

```sh
cargo test --locked -p mcbtodo-domain --lib every_rights_subset_matches_the_root_and_scope_allowlists
cargo test --locked -p mcbtodo-application --lib delegation_depth_counts_the_direct_grant_and_survives_reopen
```

[常驻服务集成测试](../apps/mcbtodo/tests/daemon_workspace_root.rs)验证多客户端、断连和重启。记录用例名、根和世代、操作前后游标、授权路径、返回码及预期可见内容。拒绝时检查业务事实未变，重试时检查没有第二次提交。无净变更也可能留下回执，应另查请求 ID。证据中不保存票据内容和私人文档。
