# Orca #42 · mcbtodo Phase 4 时间管理源码预检

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase4-time-management-preflight)。当前复测见[工程手册](../../docs/engineering.md)。

审阅日期 2026-11-25。

主审提交 `4564b3fcce355eda628cc8157779ef7463ba498f`（`Preview legacy WorkItem migration without changing the Vault`）。对照提交 `857c7993e28795c1f5d449c624d68e070dcc7355`（`refactor(daemon): extract workspace snapshot service`）。共同祖先为 `a429008d03c11e425aaf3b9b6039a5a93baa5244`。主审提交提供原生 WorkItem 估时和计划，Runtime 候选提供可注入时钟与独立 workspace watcher。两组源码分别构建和测试。

路线图取自随 Orca 会话提供的 `orca-paste-1795498204292-99290680-4515-497b-8e7d-07af1d9565c5.txt`。§7（606–712）定义时间语义和 SchedulingService、独立 TimeBlock，§17 Phase 4（2310–2327）给出验收标准，§18 Case 2/3（2448–2463）串联科研项目和 08:00 用户审批流程。以下行号默认指主审提交。Runtime 候选的专用或偏移行号单独标注。

**实际复现的主要缺口**。两份提交都允许两个针对不同 WorkUnit 的重叠提案在并发 CLI 审批后写入。两个提案都使用有效 revision，且与已存在的忙活动重叠。当前锁内校验的是目标文件版本。新排程需要在同一把 Vault 写锁里重新求占用并整体提交。原生 `planned_time` 的写入口同样接受重叠。

## 读写路径与复用边界

| 路径 | 现有语义、入口与出处 | Phase 4 接入 |
| --- | --- | --- |
| Calendar 读 | 两份提交都把 `CalendarEvent`、周期 Task、活动期、截止和嵌入 TimeBlock 组合为日历。`CalendarEvent` 有 UUID，嵌入 TimeBlock 只有 `when`/`availability`，投影以 owner UUID 表示块。主审提交 加入原生 WorkItem 和 `planned_time`，后者作为 Busy TimeBlock 行投影，和其他来源分开追加。`Busy/Free` 决定投影占用标记，活动期、截止、Task 周期发生是非忙标记。主审提交 `crates/domain/src/lib.rs:249,382–398`、`crates/domain/src/projection.rs:85–163`、`crates/vault/src/lib.rs:196–295`。Runtime 候选 `crates/vault/src/lib.rs:119–198`。 | 可复用事件展开、显示时区和旧行。Availability 需另有带工作时间、排除窗口及来源的共享查询。现有行无法唯一标识两个嵌入块，或跨移动追踪同一块。 |
| Calendar CLI/TUI/IPC | 主审提交 `apps/mcbtodo/src/main.rs:325–391` 分流直接查询与 daemon 查询，经 `crates/application/src/lib.rs:1012–1026,1274–1281`。TUI local/daemon 分流与选中键 `(id,kind,occurrence)` 在 `crates/tui/src/tui/mod.rs:91–97,452–457`。Calendar IPC 走 `VaultQueries` 的新鲜验证读取，主审提交 `apps/mcbtodo-daemon/src/server.rs:206–216,512–544`，Runtime 候选 同文件 `218–225,440–472`。 | 让新块和旧行共存，用独立 UUID 及周期发生键作为新行选择标识。复用 IPC 边界并接入真实 CLI/TUI/MCP/daemon。 |
| CalendarEvent 写 | 主审提交 `crates/application/src/lib.rs:190–247` 有独立事件及批量事件入口。`crates/vault/src/persistence.rs:1904–1963` 锁内检查 UUID，生成并发布独立 Markdown 文档。CLI 可导入 iCalendar，daemon 提供全日事件写入口。见 主审提交 `apps/mcbtodo/src/main.rs:375–391`、`apps/mcbtodo-daemon/src/server.rs:363–384`，Runtime 候选的全日事件 IPC 位于同文件 `291–312`。 | 独立文档及 ID 校验可作新块持久化参考。排程提交需要额外的跨对象占用复核。 |
| 嵌入 TimeBlock 写 | 两份提交的 CLI `vault create-time-block` 支持 Busy/Free，本地命令走 `VaultCommands`。TUI 从 WorkUnit 选中项开表单，daemon 的 `try_create_busy_time_block` 固定 Busy。`apps/mcbtodo/src/vault_cli.rs:168–180,655–669`、`crates/tui/src/tui/mod.rs:549–570,1232–1256`、主审提交 `crates/application/src/lib.rs:503–541`、`apps/mcbtodo-daemon/src/server.rs:429–450`，Runtime 候选 分别为 `414–452`、`357–378`。Vault 锁住 canonical root、载入快照、比对目标 revision、局部追加，主审提交 `crates/vault/src/persistence.rs:1697–1743,2037–2073`，Runtime 候选 同文件 `1390–1436`，主审提交 `crates/vault/src/document.rs:382–408`。 | 复用 span 校验、局部写入和锁语义，新增块身份、目标、来源、独立变更/取消、周期及例外。保留旧 CLI/TUI 入口及旧 YAML。 |
| WorkItem 估时与计划 | 主审提交 从 legacy 投影旧数据，含 `estimated_minutes: 0`。原生 v2 使用 `Option<NonZeroU32>`，`planned_time` 是可清除的单个具名时区 span。直接 CLI 对自定义 Vault 本地写，默认 Vault 经 daemon。TUI 有原生编辑动作。主审提交 `crates/domain/src/lib.rs:108–153,249–274`、`crates/domain/src/work_item.rs:14–38`、`crates/vault/src/lib.rs:381–424`、`apps/mcbtodo/src/vault_cli.rs:71–96,746–769`、`crates/application/src/lib.rs:108–128`、`crates/vault/src/persistence.rs:1229–1281`、`crates/vault/src/document.rs:145`、`apps/mcbtodo-daemon/src/server.rs:348–364`、`crates/tui/src/tui/mod.rs:1422–1452`。Runtime 候选的 `crates/domain/src/lib.rs:139–155` 只有旧 WorkUnit 字段。 | 定义纯计划日期、兼容 `planned_time` 的 busy 与去重策略，避免旧数据迁移后二次扣除。消费估时、状态、依赖、实际 Focus 和截止。明确零估时及无估时的行为。 |
| 活动期/截止 | Project、Task 和 主审提交的原生 WorkItem 可以携带活动期。CLI 创建 Project 可写起止日期，TUI/IPC 有 `CreatePlannedProject`。日期截止 CLI/MCP 可设或清，支持 Project/Task/WorkUnit。带 offset 的截止可从 Markdown 读，原生 WorkItem 截止也可手写读取。主审提交 `apps/mcbtodo/src/vault_cli.rs:138–152,636–638,674–692`、`crates/application/src/lib.rs:58–67,170–187`、`apps/mcbtodo-daemon/src/server.rs:217–236,386–405`、`apps/mcbtodo/src/mcp/tools.rs:193–198`、`crates/vault/src/lib.rs:524–530`、`crates/vault/src/persistence.rs:1745–1798`、`crates/vault/src/document.rs:333`。Runtime 候选 IPC 同文件 `226–245,314–333`，持久化 `1440–1491`。 | 活动期及日期计划可用于筛选或偏好，截止用于上界及排序。全日用户事件是否阻塞取决于 Busy/Free，活动标记不扣减可用时间。 |
| 时区与周期 | 两份提交 使用 inclusive `DateSpan` 和半开 `[start,end)` `DateTimeSpan`。时刻比较使用 UTC，输入 offset 要与 IANA zone 匹配。日期型截止保留 civil date，时刻型截止按展示区换日。本地午夜窗口处理 gap、fold 和整日跳过。两份提交 `crates/domain/src/time.rs:70–94,119–153,193–214,232–261`。CalendarRule 按日/周锚定，`through` 含尾日，定时周期保留锚点实际 offset 与 elapsed 时长。支持 gap `skip`/`next_valid` 和 fold `earlier`/`later`。当前 schema 拒绝 `exceptions`，iCalendar 导入拒绝 `RRULE/RDATE/EXDATE/RECURRENCE-ID`。`crates/domain/src/recurrence.rs:55–98,161–189,215–324`、`apps/mcbtodo/src/ical_import.rs:82–94`。Task occurrence materialize 有稳定 ID 和 revision 校验，主审提交 `crates/vault/src/persistence.rs:1379`、`crates/application/src/lib.rs:1488`，Runtime 候选 `crates/application/src/lib.rs:1372` 有对应测试。 | 复用日期和 span 原语，扩展 WorkSchedule 及周期例外。明确以原发生键标记跳过或替换，跨午夜和重叠时刻用 UTC 处理交集。 |
| MCP 提案和锁内复核 | 两份提交 MCP 使用 `list_work_units` revision，`propose_create_time_block` 入队，不写 Vault。request UUID 绑定请求内容。CLI/TUI 渲染确认后调用 `Queue::apply`。队列锁下比较所审核记录和 revision 集合，之后调用 Vault 写入口，外层 revision 集合检查发生在 Vault 写锁外。现有写入口在 Vault 锁内只重查 owner revision，与其他活动无比较。队列先持久化 `Applying`，成功存 `Applied`，可确定未写的错误回 `Pending`，中断后不确定写会 fence。`apps/mcbtodo/src/mcp/tools.rs:104–135,340–356`、`apps/mcbtodo/src/proposal_cli.rs:23–35`、`crates/tui/src/proposal.rs:10`、主审提交 `crates/tui/src/tui/mod.rs:1595–1615`、两份提交 `crates/client/src/proposal.rs:384–462,503–603,905–913`。 | 将审批绑定到所审阅的窗口、块 ID、内容和相关 revision。持有同一 Vault 锁后重读有效快照，复算工作时间、周期例外、外部占用、批内互撞及相关 revision，再原子地提交批次。参考已有图批处理 `crates/application/src/lib.rs:269`。外部编辑器可绕过合作锁，现有源码说明了最后一次检查和发布之间的窗口，主审提交 `crates/vault/src/persistence.rs:950–955`。 |
| Focus 读写 | CLI 关联仅限默认 Vault 中 legacy WorkUnit，TUI 选中项也检查 legacy 类型，此外可无关联。原生 WorkItem CLI 拒绝已实测。直接 IPC `Start` 经 fallback 交给 Timer，Timer 接收 `Option<Uuid>` 并持久化，服务端没有目标存在性校验。只允许一个会话，重启时 Running 恢复为 NeedsReview，以最近 checkpoint 为准。日报按开始地日期归整段时长并按 WorkUnit 分组。主审提交 `apps/mcbtodo/src/main.rs:217–246,437–448`、`crates/tui/src/tui/mod.rs:657–669,1232–1256`、`crates/client/src/daemon_client.rs:39`、`crates/protocol/src/lib.rs:295–308`、`crates/protocol/src/focus.rs:1–30`、`apps/mcbtodo-daemon/src/server.rs:475–507`（Runtime 候选 `403–435`）、`apps/mcbtodo-daemon/src/timer.rs:30–79,126–176`、`crates/ports/src/focus.rs:20–51`、`crates/storage-sqlite/src/focus.rs:17–79,96–114,160`。 | 统一适用目标规则及 daemon 校验，确保原生和兼容 legacy 的稳定引用以及旧 SQLite/报告可读。Focus 是实际耗时来源，和已保留日历区间分别表达。 |
| 08:00 工作流时钟 | 两份提交已有 `Schedule::cron`、TZ、fold 选择、`MissedPolicy`，`missed(RunOnce)` 选择最新发生。SQLite 在一笔事务内写运行及游标。`crates/workflow/src/schedule.rs:20–35,103–139`、`apps/mcbtodo/src/workflow_runtime_cli.rs:69–120`、主审提交 `apps/mcbtodo-daemon/src/runtime.rs:285–330`、`crates/storage-sqlite/src/schedule_store.rs:140–191`。Runtime 候选在 `apps/mcbtodo-daemon/src/scheduler.rs:124–156` 注入 clock、分派并做 admission，`runtime.rs:157–178` 驱动，Runtime 候选 SQLite `schedule_store.rs:177–235`。Runtime 候选 `apps/mcbtodo-daemon/src/workspace_service.rs:31–42,47–69,80–126` 刷新 last-good 快照和 reminders。 | 可复用 Runtime 候选的时钟和恢复测试接缝。workflow run 去重及 overlap policy 处理执行调度，planning proposal 需要独立稳定发生键、生成和审批事务。watcher 保留旧快照便于读，审批使用 Vault 写锁内的新验证快照。 |

主审提交的只读迁移预览继承旧 Task 活动期/截止及 WorkUnit 依赖、块、workflow binding、evidence 引用。`estimated_minutes: 0` 会产生 `UnsupportedEstimate` 且候选 v2 值为空，因此需保留 v1 原值及报告提示。见 `crates/vault/src/migration_preview.rs:364–413`。Case 2 的实验产物关联可沿用已有 evidence 路径，主审提交 `crates/application/src/lib.rs:96–105,455–490`，排程验收只检查它在相关操作前后的保留和读取。

## 后续任务交界

- `task_14875a16b2e3` 交付独立块模型和持久化、WorkSchedule、周期例外、共享 Availability 与冲突原语，以及 Calendar/CLI/TUI 兼容。应明确读快照与锁内纯计算入口、旧 Busy/Free 与原生 `planned_time` 的解释、稳定独立/周期标识和修订范围。
- `task_fd6e0bfcdf7c` 消费上述能力，交付确定性基础排程、revision 绑定的可审阅提案、锁内重新检查和批量提交、广义 Focus、08:00 触发及真实 CLI/TUI/MCP/隔离 daemon 验收。Runtime 候选的 clock 和 watcher 可按能力接入。主审提交的 WorkItem、迁移预览和 legacy 读取仍是验收基线。

## 实测与复跑

- 两份提交均运行了 [合成 v1 脚本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase4-time-management-preflight/verify-v1.mjs)。它用真实 CLI、MCP stdio、PTY 审批、隔离 daemon IPC。实测覆盖 offset 拒绝、DST 丢失/折叠、跨午夜及半开终点、周期尾日和拒绝例外、活动期与日期/时刻截止、Busy/Free、审批重叠反例、已应用回执重复、legacy 评论/正文/依赖、WorkUnit Focus、直接/IPC Calendar 行相等。主审提交另测原生估时/计划设置与清除、stale revision、接受重叠和 v1 文档字节保留。Runtime 候选的负例使用 legacy Task，主审提交使用原生 WorkItem。
- 主审提交的日历/周期/持久化、TUI、IPC、Focus 重启及日报、队列 fence、通用时钟与 SQLite 回滚通过。Runtime 候选的注入时钟/重启唯一性、watcher last-good、时钟迟到/重叠、SQLite 回滚通过。两个提交均实际验证了纽约 08:00 的春秋 DST 换算和 `RunOnce` 选择最近一次发生。验证范围为定向 Rust 测试和合成 CLI/IPC/MCP 流程。[定向测试日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase4-time-management-preflight/checks.log) · [08:00 时钟 fixture](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase4-time-management-preflight/check-clock.rs)
- [候选验收样本](expected.md) 规定未来可复验的预期。`WorkSchedule`、独立块/例外、Availability、基础规划、入锁冲突复核、广义 Focus 和每日规划业务均待候选实现。

从当前工作树根目录执行。需要 Rust/Cargo、Bun、util-linux `script`，以及 Cargo 依赖缓存。`CARGO_NET_OFFLINE=true` 用于本次缓存构建。日志里的 Rust 过滤命令在对应解包目录复跑。

```bash
set -euo pipefail
phase4_evidence="$PWD/evidence/phase4-time-management-preflight"
phase4_tmp=$(mktemp -d /tmp/mcbtodo-phase4-replay.XXXXXX)
trap 'rm -rf -- "$phase4_tmp"' EXIT
export CARGO_NET_OFFLINE=true CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
for phase4_profile in base runtime; do
  case "$phase4_profile" in
    base) phase4_sha=4564b3fcce355eda628cc8157779ef7463ba498f ;;
    runtime) phase4_sha=857c7993e28795c1f5d449c624d68e070dcc7355 ;;
  esac
  phase4_src="$phase4_tmp/$phase4_profile"
  mkdir -p "$phase4_src"
  git archive "$phase4_sha" | tar -xf - -C "$phase4_src"
  (cd "$phase4_src" && CARGO_TARGET_DIR="$phase4_src/build" \
    cargo build --locked -p mcbtodo -p mcbtodo-daemon)
  bun "$phase4_evidence/verify-v1.mjs" \
    "$phase4_src/build/debug/mcbtodo" "$phase4_profile" "$phase4_src/build/debug/mcbtodo-daemon"
  cp "$phase4_evidence/check-clock.rs" "$phase4_src/crates/workflow/tests/phase4_preflight_clock.rs"
  (cd "$phase4_src" && CARGO_TARGET_DIR="$phase4_src/build" \
    cargo test --locked -p mcbtodo-workflow --test phase4_preflight_clock)
done
```

应用测试通过各自的临时 HOME 访问合成 Markdown、配置、SQLite 和 socket。脚本在退出时清理该目录。归档范围是本证据目录。
