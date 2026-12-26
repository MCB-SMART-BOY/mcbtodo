# Scope 授权与协作验收

以单根 SQLite 工作区为准。授权规则见[按 Scope 授权](scope-authorization.md)和[会话权限表](scope-shell.md#授权与撤权)。测试先确认当前会话对应的 User 和 Scope，再实际执行操作。提交后换一名 User 复查可见结果，最后重启服务核对持久化的决定。

## 六机发布团队

`cargo xtask smoke cluster` 在同一台 ARM64 Linux 主机上同时启动六台 QEMU 虚拟机。每台有自己的 Linux 内核、系统账号、HOME、SQLite 工作区和 mcbtodo 常驻服务。发布服务器 A 和质检服务器 B 分别管理自己的根。B 同时是 A 的质检成员。构建员与 A、B 各有一条直连链路。

| 虚拟机 | 工作与授权 | 必须看到的结果 |
| --- | --- | --- |
| 0 发布服务器 A | 根管理者维护 `Shipping`、全员组 `Crew` 和组长组 `Roster` | 五人到齐才开始。共享项目的读者看不到根下的 `Private`，最后该项完整内容不变 |
| 1 计划员 | 在 A 有 `read,draft`，提交四项工作的依赖图 | 可以起草，持有正确证明也不能批准 |
| 2 审批员 | 在 A 有 `read,decide`，逐项核对选中行及依赖，再返回批准证明 | 可批准，不能直接完成构建 |
| 3 组长 | 通过 `Roster` 得到 `read,write,delegate` | 从指定团队授权委托构建员，在两个前置都完成后发布 |
| 4 构建员 | 在 A 经组长委托获得写权，在 B 由另一位管理者独立授权 | 负责构建、向 B 登记报告、在 A 归档。某一方撤权只影响相应工作区 |
| 5 质检服务器 B | 在 A 有独立的 `read,write`。在 B 管理 `Evidence`，给 B 本地登记的构建员账号 `read,write` | 在 A 质检，在 B 接受报告任务完成请求并撤销 B 的授权 |

`Crew` 由五名真实的 mcbtodo User 直接组成，在 `Shipping` 只有 `read`。组长退出的是 `Roster`。两种成员关系分开，才能观察委托消失后构建员仍可读取的情况。角色按本次分工选择任务。当前写权覆盖整个目标 Scope，不能据此宣称只有构建员能完成构建。

### 验收顺序

1. 比较六个内核启动 ID 和六个根 ID，要求各自互异。A 同时持有五条连接。每个成员另在本机创建一项私人工作。
2. 计划员提出 `Build`、`Check`，两者共同解锁 `Release`，随后解锁 `Archive`。拒绝两次越权操作时检查具体原因及完整游标。核对草拟与采纳记录中的计划、操作人、会话、Scope 和授权。
3. 构建员与质检员各自在自己的机器生成请求。A 收齐两份同游标请求后固定先提交构建，提交后主动断开 TCP，不交付回执。质检的旧请求必须报游标过期。质检员重读仅剩的就绪项，用新游标、新请求号提交。固定顺序使冲突可复现，不用于测并发吞吐。
4. 重启 A 的常驻服务。构建员重连后原样重发，服务返回的完整回执必须与首次提交和按请求号查询的结果相等，最新游标不前进。组长此时才能发布。
5. A 移除组长。构建员仍能读取待归档项，写入被拒。在这段只读期间，构建员直连 B 完成 `Build report`。B 撤销本地授权并复查读取被拒，A 的游标保持不变。
6. A 让组长重新入组。构建员在热状态和服务重启后都不能沿旧委托归档。组长通过原团队授权再次委托，必须生成新 ID。归档回执须指向新授权。A 的完成事件须依次对应四个工作项，各一次。各成员完成自己的本地工作，再确认各自常驻服务在线。

### 复验与边界

从仓库根目录运行。默认构建当前检出的 release 程序。也可用 `--bin-dir` 指定已有的受信任二进制目录。测试在临时目录打包镜像，退出时回收虚拟机。

```sh
cargo xtask smoke cluster
```

- 需要 `qemu-system-aarch64`、`/usr/bin/ip`、`strip`、`ldd`、`find`、`cpio`。每台虚拟机分配 1 个虚拟 CPU 和 768 MiB 内存，六台共 4.5 GiB，另需模拟器与构建空间。使用 TCG，无需 KVM。
- 默认选择 `/usr/lib/modules/$(uname -r)/vmlinuz`，也可设置 `MCB_CLUSTER_KERNEL` 指向可读的 ARM64 内核。需要内置 QEMU virt 平台、串口、virtio-mmio、virtio-net、IPv4、initramfs、devtmpfs、procfs 和 sysfs 支持。
- [启动器](../xtask/src/cluster.rs)用六对匿名套接字连接客体虚拟网卡，不挂载宿主工作区，不开放宿主端口。必须收到六个客体各自的成功标记。任一客体失败、提前退出或整组超过 240 秒，命令失败。
- [协作脚本](../xtask/src/journeys/crew.rs)只在隔离客体间交换固定业务步骤。测试程序依专线分配本机测试会话，凭据不离开各自服务器。两边均经真实 CLI 和常驻服务执行授权、写入和回执判断。网络只承载演练消息。当前产品的本地连接仍要求 `SameUser`，演练不验证原生跨账号登录、远程身份认证、数据库复制或故障切主。构建与质检使用样例工作项，不运行外部编译或制品发布。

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

## 后续验收

- **同一团队获授两个项目的权限。** 团队在 A 和 B 都有 `read,write,delegate`，甲另有 A 的个人读权，并通过团队向丙委托两个项目的读权。把甲替换为乙。甲只可读 A，乙可读写 A 和 B，丙的两条委托同时失效。重启后复验。
- **撤权与提交排队。** 固定两种处理顺序。先提交再撤权，原决定和审计保留，后续操作按现有权限判断。先撤权再处理写入，失去最后一条写入路径时拒绝且不产生该请求的成功回执。
- **跨系统账号。** 目前常驻服务要求同一操作系统账号。不同 mcbtodo User、多个会话或独立 HOME 可验证业务授权。离线[换机恢复](migration.md#单根-sqlite-换机演练)只能验证新世代接管。跨账号入口开放后，由教师和学生分别使用自己的系统账号，核对学生只能使用共享范围，撤权后教师仍能继续工作。
