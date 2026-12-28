# 一次计划编辑怎样提交、恢复和刷新视图

先区分两种计划。CLI、TUI、桌面与 Agent 共用的草稿、选择、审批和撤回见[共享日计划](day-plans.md)。这里的 `vault apply-plan` 接收已经确定的字段变更，适合在一批文档上同时改依赖、父任务和截止日。只有绑定私有决定的日常计划自动续发。

- [在副本上提交一次](#批次的业务边界)，检查实际写入数和每项新修订。
- [发布中断时保留现场](#多文件发布和中断恢复)，先区分待恢复决定与外部冲突。
- [历史实验](#分阶段测量)使用 2026-12-18 基于 `21586d0` 的开发工作树、Linux AArch64 和 Rust stable 1.100.1，输入为仓库样例临时副本及合成图。[多机分工](#进程多核与跨机器的分工)保留设计建议。

## 批次的业务边界

[应用命令](../crates/application/src/lib.rs)的 `apply_plan` 一次提交一项计划决定。支持修改已有 Project、Task、WorkUnit 的截止日，替换 WorkUnit 的直接前置列表，以及把 WorkUnit 移到同项目的另一个 Task 下。后者修改父引用，保留文件路径和工作单元 UUID。截止日表单和依赖编辑共用[计划校验](../crates/vault/src/persistence/plan.rs)。CLI 的即时设置和清除截止日直接使用锁内版本，已打开的表单和批次仍须提供所读版本。

以下只操作本人新建的本地 Markdown 样本。若当前以受托身份工作，保留原会话，另开自己的练习终端。子进程只对样本使用本地读写权限，结束后父终端的环境不变。

在 Linux 完整 Git 检出的根目录执行 `work=$(mktemp -d /tmp/mcb-plan.XXXXXXXX)`，把下列 JSON 保存为 `"$work/plan.json"`。它对应 [Demo](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/projection-vault) 两份原始 Markdown 的小写 SHA-256，依赖方向翻转，第二份同时清空截止日。任一字节变化都会令原版本失效。

```json
[
  {
    "id": "30000000-0000-4000-8000-000000000001",
    "expected_revision": "2980fe5844447043437fa9a063780f7a9edb0617507b4035a216264d620de4d3",
    "changes": [
      {"field": "depends_on", "value": ["30000000-0000-4000-8000-000000000002"]}
    ]
  },
  {
    "id": "30000000-0000-4000-8000-000000000002",
    "expected_revision": "c41953a1bec32da0261379e73c014f6ecbd3e413eb420faf9e1f84cdca7f4dbd",
    "changes": [
      {"field": "depends_on", "value": []},
      {"field": "deadline", "value": null}
    ]
  }
]
```

```bash
(
  set -eu
  [[ $work = /tmp/mcb-plan.???????? && -d $work && -O $work && ! -L $work ]] &&
  [[ -f $work/plan.json && ! -e $work/vault && ! -L $work/vault ]] &&
  unset MCB_SESSION MCB_VAULT &&
  cp -R tests/fixtures/projection-vault "$work/vault" &&
  cargo run --locked -- --vault "$work/vault" --timezone UTC vault apply-plan < "$work/plan.json" &&
  cargo run --locked -- --vault "$work/vault" --timezone UTC validate
)
```

- `written` 返回实际替换的文件数，`revisions` 为所有目标 UUID 到最终摘要的映射。产生持久决议时，`receipt` 带有决议摘要、库身份、实际变化的前后版本和有序事件 ID。普通单文件计划和无变化的计划返回 `null`。再次发送相同的过期版本会失败。当前接口没有跨请求的操作编号和持久化应答，连接中断后先核对结果。
- 设置日期使用 `{"field":"deadline","value":{"kind":"date","value":"2026-12-29"}}`，清除必须显式给出 `null`。换父使用 `{"field":"parent_task","value":"f9ecb4cd-b6d7-5f33-b4fa-c7a9d22d066a"}`。
- 同一 UUID 的编辑引用同一个初始版本。同一字段以后一次赋值为准。拒绝空计划、空编辑、冲突版本、非法目标和最终依赖环。最终值未变的字段跳过，全部抵消则无发布。仅校验最终关系，允许逐条执行会短暂成环的改边。
- 每批获取一次写锁。独立写入完整核对，连续会话按[变化捕获](vault-capture.md)检查证据。每个改变的目标生成一份候选，解码并比较类型、标题和预期字段。日计划按已选择的前置变化校验，完整列表只对改动行求差。发布完成后，匹配的回执让会话直接安装拓扑变化。冷启动和缺少可靠基线时仍须建立完整图。
- 开放编辑时，依赖替换还会核对结果中所有直接前置的原文。单写入者的普通单文件依赖变更若持有同一份写前快照，且监听覆盖连续、没有待处理事件，只复核目标及新增前置。日计划保留审核签名，多文件发布保留恢复所需的完整保护记录。完成操作仍核对使完成合法的前置。
- 批量创建新节点沿用[目录发布](../crates/vault/src/persistence/graph_batch.rs)，新 UUID 可能与任一目录中的外部新文件冲突，暂存后仍核对一次全局清单，输入相同则省去再次解析和建图。完成事实、工作流、周期实例、批量创建和删除各有语义，未合入计划编辑。节点删除测量是对外部删除的响应。当前批量入口为应用层和 CLI，独立 CLI 的写入在常驻服务中由文件监听捕获。

## 多文件发布和中断恢复

多文件计划、日计划、交互 `done` 和 `done --stdin` 共用[发布实现](../crates/vault/src/persistence/plan/publication.rs)。带决议的操作要求 Unix 目录同步。普通单文件计划只有一次目标原文核对、替换和父目录同步，省去决议。直接读取目录的外部程序可能看到多份文件的中间组合。最后一次核对与改名之间还存在竞争，不要让多台机器直接写同一个共享目录。

1. 在目标同目录暂存正文并保留权限。每组至多 32 份文件，包含当前线程，逐个调用同步。连续会话检测到目录同步较慢时并行等待。否则多份正文先用第一份试测，达到 250 µs 再并行。决议临时文件可与末组正文共同同步。所有同步成功后才发布决议。
2. 核对所有目标、只读输入、决议字节、库身份，以及完成所需的事件库身份和尾部。以不覆盖已有文件的方式发布根目录的 `.mcbtodo-plan.pending`，同步根目录。文件是 SHA-256 校验行和 JSON，含 UUID、相对路径、前后摘要、补丁和暂存名。摘要用于发现损坏，不能认证写入者。
3. 逐项复核暂存的字节、类型、链接和目标权限、原文。计划按 UUID 顺序替换，完成操作按依赖顺序替换。按父目录去重，同步慢时并行等待。核对最终目标与只读输入，完成操作在 SQLite 事务返回后再次核对。检查并移除决议后再次同步根目录。会话据此安装候选和已验证的拓扑变化，继续核对监听回声。
4. 协作读取者取得已有锁的共享访问权，锁忙时等待或报错。原先没有锁且捕获期间出现首个写锁时，放弃该次观察。未完成的决策会阻止正常加载、发布、备份校验和投影导出。Linux 监听也处理只有决策文件出现或消失的情况。

**遇到发布结果不确定时**，暂停外部编辑，按[恢复指南](recovery-daily.md#仍有待恢复的写入)保留整个库、隐藏文件和本机私有状态。下面只适用于有权恢复该本地 Markdown 库的维护者。先核对备份、同版本程序、原使用者和 HOME。持有受托票据时，请交由库主核对，不能靠移除会话变量取得授权。

在自己的 Bash 中，将 `vault` 和 `tz` 分别设为原库的绝对路径和原时区。用 Bash 数组明确指定核过版本的原程序，例如 `restore_cli=("/原安装目录/usr/bin/mcbtodo")`，把示意路径换成已核对的绝对路径。按提示从事前保存的记录中输入原库的规范路径、`vault_id` 与时区，用 jq 对照。记录不全、身份文件缺失或目录不一致时停下，不要用待确认目录里的值替代原记录。

仅在上面的练习中，留在同一检出根目录，执行 `vault="$work/vault"`、`tz=UTC` 和 `restore_cli=(cargo run --locked --)`。沿用提交计划时的源码和锁，无需安装 `mcbtodo`。按提示分别输入该练习目录下 `vault` 的完整路径、`11111111-1111-4111-8111-111111111111` 和 `UTC`。练习正常结束时应看到 `recovered: false`。

```bash
(
  set -eu
  [[ -n ${restore_cli[0]} ]] &&
  [[ $vault = /* && -d $vault && -n $tz && -f $vault/.mcbtodo-vault.json ]] &&
  read -r -p '原库规范路径 ' original &&
  read -r -p '原库 vault_id ' identity &&
  read -r -p '原时区 ' zone &&
  [[ -n $original && $original == "$(realpath -e -- "$vault")" && -n $identity && $zone == "$tz" ]] &&
  jq -e --arg id "$identity" '.vault_id == $id' "$vault/.mcbtodo-vault.json" >/dev/null &&
  unset MCB_SESSION MCB_VAULT &&
  "${restore_cli[@]}" --vault "$vault" --timezone "$tz" vault recover-plan &&
  "${restore_cli[@]}" --vault "$vault" --timezone "$tz" validate
)
```

恢复在独占锁内检查决策、身份、路径和每份摘要。已替换的保留，原版本按记录生成预期内容，任何第三种内容都会阻止覆盖。即使中间图有环，也可以先构造最终图并完整校验。重新同步根目录后，复用内容、类型、链接数与权限已核对的暂存文件，缺失时从补丁重新生成并同步。完成剩余替换与目录同步后清除决策。损坏、身份不合或外部冲突需要核对备份及编辑，保留原件，不能靠删除日志解锁。

成功收尾的 `recover-plan` 返回 `recovered: true` 和由同一决议计算的 `receipt`。`recovered: false` 与 `receipt: null` 只说明当前没有待处理决策。若最后一次根目录同步失败或调用者丢失应答，仍需核对目标摘要。决策写入前进程消失可能留下未登记的隐藏临时文件，不自动删除来源不明的文件。测试覆盖进程退出和恢复过程中再次退出，未验证突然断电、存储设备故障或恶意并发改写。

## 分阶段测量

业务提交、恢复和替代存储的另一组对照见[业务提交与恢复](vault-commit.md)。下表保留早期实现的数据，文件同步分组和计时口径有过变化。

本节记录引入 Meros Runtime 前的实验，当时每批都先同步第一份文件。当前实现的同会话暂存策略和独立对照见[迁移实测](meros-runtime.md)。

[测量程序](../apps/mcbtodo/examples/vault_views.rs)复用[上轮四种模式](vault-views.md)，对照逐个写入与一次合批。同组内的两个方案从相同原始字节出发，各自在所有写入后仅查一次，交替顺序。计时包括写入、投影、协议编解码、客户端应用和一次标题子串搜索。每次停表后用独立加载核对依赖图、大纲、日历、提醒和搜索。外部编辑的写文件动作、进程启动、socket、去抖和终端绘制未计入。

内存盘固定 CPU 19，四种读取策略轮换各 9 轮，共 4,536 条响应。实盘使用本机 Btrfs 临时目录，允许 CPU 12 至 19，按两轮一组交替运行串行和自适应暂存，共 4 组，每个版本 8 轮，每轮 35 条响应。串行对照只将首文件耗时阈值提高到 3,600 秒。未清系统文件缓存。表中时间为中位数，单位 ms，各列单独取中位数。

| 样本和介质 | 文件 | 逐份提交 | 合批 | 逐份与合批耗时比 |
| --- | ---: | ---: | ---: | ---: |
| Demo，2 节点，tmpfs | 2 | 0.366 | 0.297 | 1.23 |
| Rust OS，3 节点，tmpfs | 2 | 0.344 | 0.276 | 1.25 |
| 合成 128，tmpfs | 16 | 6.722 | 1.273 | 5.28 |
| 合成 1,024，tmpfs | 2 | 5.428 | 2.865 | 1.89 |
| 合成 1,024，tmpfs | 16 | 41.777 | 3.556 | 11.75 |
| 合成 1,024，Btrfs | 2 | 47.512 | 59.584 | 0.80 |
| 合成 1,024，Btrfs | 16 | 363.165 | 84.913 | 4.28 |

### 1,024 节点，16 份截止日

| 阶段 | tmpfs 合批 | Btrfs 串行合批 | Btrfs 自适应合批 |
| --- | ---: | ---: | ---: |
| 写前完整核对，含锁等待 | 2.583 | 3.269 | 3.249 |
| 其中清单和内容读取 | 2.342 | 2.875 | 2.887 |
| 合并、生成和校验候选 | 0.315 | 0.334 | 0.335 |
| 暂存与文件同步 | 0.141 | 140.902 | 44.020 |
| 决策持久化 | 0.067 | 19.379 | 17.896 |
| 目标、引用和暂存核对 | 0.148 | 0.683 | 0.667 |
| 替换 | 0.061 | 1.318 | 1.275 |
| 目标父目录同步 | 0.003 | 8.629 | 7.948 |
| 清除决策及根目录同步 | 0.009 | 8.745 | 8.089 |
| 查询响应 | 0.217 | 1.358 | 1.353 |
| 总耗时 | 3.556 | 184.172 | 84.913 |

- 逐份提交核对 16 次，合批核对 1 次。写前源文件读取从 16,496 降为 1,031。热会话的源文档解析为零，另有 16 份新候选的解析、32 次目标防冲突复读和 16 次暂存校对。提交后的共享查询没有重新扫描和解析。独立计时的监听回声在 tmpfs 上读 16 份、解析 0 份，返回 0 行，耗时 0.199 ms。
- 截止日变化无需建图。两文件翻转依赖、换父并改截止日的批次在 tmpfs 上共 3.478 ms，候选 DAG 校验 0.385 ms，投影复用该图。Btrfs 上相同操作共 60.014 ms，DAG 校验 0.407 ms。多线程优化优先放在耗时的暂存同步上。
- 两文件合批在 Btrfs 上的决策持久化和最后清理分别花 18.025、8.944 ms，节约的扫描和目录同步抵消不了固定成本。相关变更仍应一起提交，独立请求无需凑批。不能拿逐份提交模拟一项需要原子可见的关系翻转。


### 恢复成本

[专用测试](../crates/vault/src/persistence/plan/publication/tests.rs)在两份文件翻转依赖时让子进程直接退出。每个退出点分别运行 9 轮，CPU 19，临时目录使用 tmpfs 和 Btrfs。恢复时间只计算获取写锁到返回，排除故障构造。另测重复中断、暂存缺失、日志损坏、目标或暂存被改写及再次执行。下表是 1,024 节点 Btrfs 的中位数。列名中的“重建”指从补丁重新写入并同步所有剩余候选的对照实现。

| 退出点 | 待替换 | 重建总计 | 复用总计 | 读决策 | 读清单 | 核对与重现 | 最终校验及复读 | 重同步根目录及替换 | 目录同步与清理 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 决策已同步 | 2 | 52.529 | 34.252 | 0.052 | 4.140 | 0.150 | 9.217 | 0.120 | 20.500 |
| 已替换第一份 | 1 | 45.157 | 33.010 | 0.049 | 4.093 | 0.105 | 9.139 | 0.057 | 19.434 |
| 已同步目标目录 | 0 | 22.376 | 22.337 | 0.073 | 4.290 | 0.013 | 9.358 | 0.005 | 8.056 |

tmpfs 对应的复用总计为 11.986、11.926、11.865 ms。重启后没有可信的进程内基线，完整解码与校验约 9.6 ms，继续保留。实盘上恢复两份文件时，复用把替换阶段从 17.054 ms 降至 0.120 ms。决策文件只用于尚未完成的发布，完成后无法充当同步历史。

### 结构变化

[路径捕获](../crates/vault/src/session.rs)在 Linux 连续监听和已知项目内处理工作单元的增删、改名和换父。完整核对后可使用同一条结构更新路径。它检查文件类型、链接、路径和删除是否成立，按 UUID 关联改名。缺少可靠监听、遇到不确定路径或目录变化时回到全库核对。错误修复、基线缺失、切换窗口或客户端落后太多时允许全量响应。

| 1,024 节点，tmpfs，delta | 上轮总耗时 | 当前总耗时 | 捕获 | 图投影 | 大纲 | 编码 | 客户端应用 | 读 / 解码文件 | 响应行 / 字节 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 新增叶节点 | 12.784 | 0.136 | 0.037 | 0.019 | 0.011 | 0.005 | 0.015 | 1 / 1 | 3 / 1,026 |
| 删除叶节点 | 12.884 | 0.095 | 0.029 | 0.008 | 0.001 | 0.004 | 0.007 | 0 / 0 | 3 / 567 |
| 同内容改名 | — | 0.086 | 0.030 | <0.001 | 0.002 | 0.004 | 0.004 | 1 / 0 | 1 / 544 |
| 同项目换父 | — | 0.094 | 0.033 | <0.001 | 0.006 | 0.004 | 0.007 | 1 / 1 | 2 / 635 |
| 去掉已有依赖边 | — | 0.577 | 0.512 | 0.005 | 0.003 | 0.005 | 0.006 | 1 / 1 | 3 / 951 |

上轮是 12 月 17 日的历史基线，删除前多了换父和改名两个新场景。不能把跨版本差异全部归给单个算法。本轮对同一次新增，独立读取与完整响应为 36.843 ms，共享读取与完整响应为 9.247 ms，完整核对加结构补丁为 5.722 ms，按路径加结构补丁为 0.136 ms。后两者均返回 3 行，完整核对仍读 2,062 份源文件。减少读取和传输两者都有收益。

- [领域图](../crates/domain/src/graph.rs)沿用最小可用 UUID 优先的拓扑序。新叶节点不会改变其他节点何时可用，直到它的前置都已出现且它会赢得下一次排序时才插入。删除前检查其余节点没有引用它。穷举全部 543 种四节点 DAG，与完整重建比较了 43,440 组插入及回退、2,172 个删除选择。旧快照仍在使用等情况下可退回完整验证。
- [图投影](../crates/application/src/meros_graph/live.rs)更新受影响的直接关系、反向列表和阻塞状态。[顺序更新](../crates/application/src/meros_graph/rows.rs)针对单行直接平移索引，一般重排用旧位置的最长递增子序列找出可保留相对顺序的行。[协议](../crates/protocol/src/views.rs)按旧位置和 UUID 删除，按最终位置插入或替换。移动可由一次删除和一次插入表达。服务端保留一跳供多个客户端读取。窗口内日历有变时仍替换整个窗口。
- 删除的引用检查、位置更新或向量移动仍可能线性扫描。已有节点改边由 Meros DAG 处理，变动范围取决于受影响的顺序区间。冷启动和缺乏可信基线时重建。标题搜索在客户端扫描大纲。后续按实际图形状核对增量更新收益。

## 进程、多核与跨机器的分工

[并行实验](../crates/application/tests/concurrent_views.rs)在同机两个隔离的 Vault 各自运行一个图服务，工作单元 UUID 刻意重复。每对操作在两个库各提交一次依赖变化并读一次已提交的视图。tmpfs、CPU 5 至 8，两种模式各预热一次，交替 12 轮，轮末独立重读校验。每库 2 个节点时每轮 48 对，每对中位耗时从 216.84 降到 131.09 µs。每库 128 个节点时每轮 12 对，从 824.54 降到 545.75 µs。同库测试要求协作读取只见完整旧版、完整新版，或在锁冲突后重新获得完整基线。

**建议先把工作拆给多个计算者，把一个 Vault 的提交顺序交给一个写入者。** 本次只验证了本地多线程、进程退出恢复、客户端协议和独立 Vault 并行。部署的服务没有跨机协调器。

| 现有实现 | 可复用的概念与位置 | 业务边界 |
| --- | --- | --- |
| [应用图服务](../crates/application/src/meros_graph.rs)与 [Meros 适配器](../crates/meros-adapter/src/live.rs) | Meros 可选运行时提供单分区命令队列和可共享的批次回执。同步计算接口保留 | 业务 UUID 映射、阻塞规则、父任务、Markdown、日历仍由 mcbtodo 负责 |
| [多视图协议](../crates/protocol/src/views.rs)与[会话](../crates/vault/src/session.rs) | 当第二个消费者需要时，抽出基准版本、结果版本、明确删除、缺口后完整重建的通用约定 | 行位置、日历窗口和搜索属于应用。进程内版本不能充当远端持久游标 |
| [工作流端口](../crates/ports/src/workflow.rs)、[执行器](../crates/execution/src/lib.rs)和 [SQLite](../crates/storage-sqlite/src/run_store.rs) | 独立执行层可借鉴有期限的执行权、尝试编号、过期结果拒绝与取消。带副作用的结果不明要进入核查 | Agent、审批、预算、通知、脚本隔离和具体 SQL 保留在应用。当前尝试编号只保护本地事务 |

1. **本机异步。** 图服务已切换到有界队列，提供异步提交和共享结果。[Daemon](daemon-submission.md) 已合并同版本在途查询，并对比了真实 IPC 开销。下一步继续评估计时器延迟和慢客户端影响。独立库并行时还需计入每个库的暂存线程。不要跨异步等待持有数据库事务或可变图借用。
2. **同一任务分工。** 协调端冻结输入版本和子任务清单。不同进程或机器可以并行计算互不依赖的子图、验证或候选结果。汇总时先校验输入版本、完整性和当前执行任期，再对跨分片依赖做全局验证，一次提交。优先验证两台本地进程乱序返回、重复回复、取消和执行者消失。外部副作用需使用下游幂等键或人工核查，不能因超时就重复执行。
3. **网络与接管。** 按 Vault 身份路由到唯一有权提交的服务。请求携带操作 UUID、载荷摘要、期望版本和已认证主体。持久化去重结果、提交序号和待发送事件，让同一请求重试返回同一结果，有缺口的副本用快照重新追赶。主节点切换要求存储端拒绝旧任期写入，网络分区期间无法确定权限的一侧暂停写入。先测断线、重复、旧任期、丢失应答和故障接管，再讨论子图分片。当前 Markdown、SQLite 文件和单次恢复日志都不能独立提供这套协议。

适配器使用[注册表](dependency-maintenance.md)中的 [Meros 入口库](meros-integration.md)，图服务使用可选 Runtime。业务计划在写锁内取得同一份已发布状态，释放锁后再构建投影。跨进程传输和耐久日志仍由应用选择。[执行与实测](meros-runtime.md)区分应用层提交和 Store 的事务版本。

## 如何读旧实验与复现

先选目标。要核对当前 [Markdown 文件路径](vault-markdown.md)，先跑[小规模检查](vault-stages.md#从一次小规模核对开始)。只想理解上表中的历史差异，可直接读[早期记录](#核对早期记录)。两者都需要完整检出。示例在编译时记下的源码目录下找 `tests/fixtures`。只搬二进制、删除原目录或改用精简源码包会缺输入，换目录后要重新构建。

### 核对当前计数

[增量依赖维护](https://github.com/MCB-SMART-BOY/mcbtodo/commit/78695e5562f5ce4b65c90002acad858907792452)落地后，写入侧使用[增量计划](../crates/vault/src/persistence/plan.rs)。`app_edge_flip` 修改两份文档，去掉一条依赖并加上反向依赖。`plans[0]` 应有 `candidates=2`、`graph_builds=0`、`edge_edits=2`。还要检查第一项的新依赖、第二项的新父任务和读侧结果。`delta` 模式下 `stages.vault.graph_reused=1` 记录的是读侧复用。

[v0.12.0 中的示例](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/apps/mcbtodo/examples/vault_views.rs#L317)和提交 `412ece2` 仍要求全图构建一次。它们会在这一步退出，缺少 `app_edge_flip`、`edge_flip_echo` 及后续记录。遇到这种失败，保留错误和部分输出，换用已更新的完整检出重测，不要拿残缺结果计算分位数。

### 用同一组参数复测当前检出

在 Linux 完整检出的根目录用 Bash、jq 和最新 Rust stable 运行，采用主机默认编译目标。第一组用系统临时目录。第二组用 `disk`，先在待测文件系统上创建空的私有目录并将它的绝对路径赋给 `disk`，用 `findmnt -T "$disk"` 确认挂载点。目录名不能证明使用了 Btrfs。只需核对功能时，可先跑前述小规模检查。

默认由系统调度，无需安装 `taskset`。上表的 CPU 19 和 12 至 19 是原 Linux AArch64 实验机的编号。要固定处理器，先用 `taskset -pc $$` 查看当前进程可用的编号，再替换下方两个空数组。例如可用编号为 0 至 3 时，改成 `first=(taskset -c 3)` 和 `second=(taskset -c 0-3)`。对照时记录亲和性和临时目录所在的文件系统。

```bash
(
  set -euo pipefail
  [[ $disk == /* && -d $disk && -O $disk ]]
  first=()
  second=()
  cargo +stable build --locked --release -p mcbtodo --example vault_views
  tool=$(cargo +stable metadata --locked --no-deps --format-version 1 | jq -er '.target_directory + "/release/examples/vault_views"')
  reports=$(mktemp -d "$disk/views.XXXXXXXX")
  printf '输出目录 %s\n' "$reports"
  "${first[@]}" "$tool" 9 all > "$reports/vault-plans.jsonl"
  TMPDIR="$disk" "${second[@]}" "$tool" 8 delta synthetic-1024 > "$reports/vault-disk.jsonl"
  check_views() {
    jq -se --argjson rounds "$1" --argjson fixtures "$2" --argjson modes "$3" '
      group_by([.fixture,.trial,.mode]) |
      map([.[0].fixture,.[0].trial,.[0].mode]) ==
        [($fixtures | keys[]) as $f | range($rounds) as $i | $modes[] as $m | [$f,$i,$m]]
      and all(.[]; length == $fixtures[.[0].fixture] and .[0].case=="cold" and
          .[-2].case=="app_edge_flip" and .[-1].case=="edge_flip_echo")' "$4"
  }
  check_views 9 '{"demo":28,"rust-os":28,"synthetic-128":35,"synthetic-1024":35}' \
    '["delta","independent","shared","verified_delta"]' "$reports/vault-plans.jsonl"
  check_views 8 '{"synthetic-1024":35}' '["delta"]' "$reports/vault-disk.jsonl"
  printf '两组检查通过\n'
)
```

第一组按 4 类样本、9 轮、4 种读取模式得到 144 组，第二组为同一种样本的 8 轮。检查逐一核对分组、行数、起始场景、翻边和末尾回响。Demo 与 Rust OS 每组 28 条，两个合成样本每组 35 条，只适用于这里列出的当前输入。中间缺一条会报错，条数相同仍须核对具体内容。只有命令成功且结果齐全后，才比较同一输入和同一口径的多轮记录。以上均使用当前实现，不会自动切到旧的串行对照。

`plans[]` 按提交列出写入分段，`stages.writes` 是写前捕获的内部开销，`stages.vault` 是查询的捕获开销。`capture_reads` 统计源文件读取，`guard_reads` 和 `staged_reads` 分列额外核对。`vault_views` 的 `recover` 场景是修复损坏的 Markdown 后恢复视图。多文件决策的恢复请看独立的 `measure_plan_recovery`。

### 核对早期记录

原实验基于 `21586d0` 的未提交工作。单独检出该提交没有 `vault_views.rs`。示例与本文首次一同入库的是 [756b8b5](https://github.com/MCB-SMART-BOY/mcbtodo/commit/756b8b52e2899a9c4883c080f09789f8dc22bbc5)。要复核早期程序，可用 [v0.2.3](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.2.3)，该标签的示例与计划实现和首次入库的对应文件逐字一致。其余依赖、工具链和机器条件另计。[旧存储布局](release-0.2.md)、[WorkItem 迁移](migration.md)和[只读投影](exchange.md)限定当时的输入。

在包含该标签的完整 Git 检出根目录，用下列命令创建独立副本，按那一版的锁文件运行一轮。存档目录需有足够的编译空间。若本机没有标签或缓存缺对应公开依赖，先核准来源和提交，再在可联网的开发环境准备同一版本的依赖。不要更新旧锁来凑齐依赖。

```bash
(
  set -euo pipefail
  old=$(git rev-parse 'v0.2.3^{}')
  test "$old" = 7f54327ea3a0ce7be5c8699304d9ca04e05279eb
  archive=$(mktemp -d "$HOME/vault-views-tag.XXXXXXXX")
  printf '历史副本 %s\n' "$archive"
  git archive "$old" | tar -xf - -C "$archive"
  cd "$archive"
  export CARGO_TARGET_DIR="$archive/legacy build"
  cargo +stable build --locked --release -p mcbtodo --example vault_views
  "$CARGO_TARGET_DIR/release/examples/vault_views" 1 all synthetic-128 > views.jsonl
  jq -s 'group_by(.mode) | map([.[0].mode, length, .[-1].case])' views.jsonl
)
```

该版本的小样四种模式各 35 条，末项都是 `edge_flip_echo`。这一轮核对早期示例能否走完，不能还原未提交工作树或上表的耗时。另测恢复或独立分区时回到当前检出，在各自的独立目录按[工程手册](engineering.md#哪些实验值得跑)执行。早期参数为 `MCBTODO_RECOVERY_TRIALS=9 TMPDIR="$disk" taskset -c 19 cargo xtask bench plan-recovery` 与 `taskset -c 5-8 cargo xtask bench partitions`。
