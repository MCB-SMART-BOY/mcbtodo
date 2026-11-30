# 验收证据与续接顺序

每条证据记录执行时的源 SHA。净化重建与原提交的映射见 [refs.json](../refs.json)。原报告中的 checksum 对应原文件字节。涉及路径替换或移出的副本从私有 bundle 或归档恢复后再按原 SHA-256 校验。

| 阶段 | 已有证据 | 新机续接 |
| --- | --- | --- |
| 0 · 固定基线 | `main` 的 `a429008d03c11e425aaf3b9b6039a5a93baa5244`，#3/#4/#11/#12。`phase0-vault-journey` 的 `100794459551e92c3f421f953a22c93406214baf` 保存 CLI、真实 MCP stdio、PTY 和备份恢复样例。 | 建一份隔离 Vault，复用历史 Workflow、Inbox 与备份恢复口径。 |
| 1 · WorkItem／Runtime | #24/#30/#37/#39 联合 Runtime，#34 的 `978073c96bc15894d33d0eab735bc505ca93982d`、#8 的 `c1af6e298c31794341be5647ff45815d201a5cf8`，以及 #38/#47 迁移预览与写入。 | 用 `phase1-workitem-joint-recheck` 和 `workitem-migration-*` 检查历史语义、原生层级、ID、回滚、Binding／Evidence；#44 待做。历史验收临时 SHA 的缺口见下。 |
| 2 · 查询／批量 | #55 综合候选原 `d86fb86530df2a21c259f31b3e8ff4241cf05d67`。报告和回放见 `evidence/phase2-joint-acceptance/`。 | 联合核对 Saved Views、查询、批量恢复和大月历 IPC。 |
| 3 · TUI／Case 1 | #56–#59，验收代码 `0dcac9eff4488a47141e91a16e48033d782588a1`，同树未提交文档和回放证据已保存在 `wip/phase3-joint-acceptance-evidence`。 | 优先检入正式证据，对同一代码复验 Linux PTY、命令／焦点、失效与交互性能。完整 Outline IPC P95 仍为 54.410 ms。 |
| 4 · 时间／Case 2–3 | #42 的 fixture，#65/#66 的科研项目与每日规划样本，#60 的 `d68e6074850bd7bd3c2878700c3e29c3809651ba` 及证据 `82e74f2c4e81688c3a0af44630072d0e2c2541fa`。报告 `evidence/phase4-scheduling-product/report.md` 记录 848 项测试与真实 CLI。 | 先复跑 `checks.tsv` 和 `replay.mjs`，再接入 TUI／Daemon IPC／MCP 审批与联合 Runtime `task_14875a16b2e3`。 |
| 5 · Workflow／Case 4 | #61 的独立类型化 Query 切片 `phase5-workflow-typed-query`，#63/#64 的研究 Workflow、执行节点及归档。 | 复跑已发布 revision 与恢复门禁，联合验证 typed IR、可运行节点及副作用恢复。 |
| 6 · 事件／资源 | #45 `phase6-event-resource-baseline` 与 `runtime-joint-acceptance` 的原 `857c7993e28795c1f5d449c624d68e070dcc7355`。Runtimes 的未提交 fixture 和日志在对应 WIP。 | 对固定候选验收持久重播、失败与重复事件、资源和预算队列、Wait/Approval 与租约。 |
| 7 · Context／Case 5 | #62 `phase7-case5-fixture` 的合成 Git／GitHub 等离线样本。 | 实际授权的 Provider、上下文检索、权限与 stale 拒绝，以及产物 Evidence 仍待联合验收。 |
| 8 · 产品／同步 | #67 Linux 生命周期原报告 `evidence/phase8-linux-install/report.md`，源码 `8518291289b79f4d3c6bf3c532b9f57cc331598a`，证据 `1bf94cf95cb7a181e3f38227a5b3df28ee8f1d14`。#68 离线交换 `279a79411006fa11043eafbe5e5726ffa87c2849`，报告 `evidence/phase8-logical-sync/report.md`。 | 先按 #67 报告验证已引导、可丢弃 Linux 环境下的 systemd 安装与服务生命周期，并补受管安装和冲突回滚。随后完成 #28 macOS／Windows 实机与跨文件系统传输，运行 #33 的同 SHA 全旅程验收。 |

## 固定链接和复跑

- #55 的候选和复跑脚本。[Phase 2 联验报告](https://github.com/MCB-SMART-BOY/mcbtodo/blob/b06caf6290a442b4812855db517dd587e1749c6f/evidence/phase2-joint-acceptance/report.md)
- #59 的 Linux AArch64 输入包含 10,244 项，实测反馈 P95 最高 21.132 ms，进程内正常渲染最大 6.209 ms，完整 Outline IPC P95 54.410 ms。具体采样、脚本与门禁退出码均在报告和 `results/`。事项列表采样时仍显示进行中，Run 中的 `task_72d5997d47fa` 已完成。[Phase 3 联验报告](https://github.com/MCB-SMART-BOY/mcbtodo/blob/ea8f2ebb8d264e2195ec5d52798b13a5b68751e3/evidence/phase3-joint-acceptance/report.md)
- 独立 TUI Run `run_5a5cb7d66b8f` 交付 `task_de6ad9231fe3`，Worker 报告隔离真实 PTY 及 6 项回归通过。检出后可运行 `cargo test --locked -p mcbtodo-tui calendar_tests`。早先记录的临时 PTY 目录已找不到。[日历 Esc 返回代码](https://github.com/MCB-SMART-BOY/mcbtodo/commit/bfe3384f4d91db3f8a382d34e45b79062a51db78)
- #60 在新机可使用 `cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker`，接着运行 `bun evidence/phase4-scheduling-product/replay.mjs target/debug/mcbtodo target/debug/mcbtodo-daemon`。事项列表采样时仍显示进行中，产品切片 `task_04535e61fe65` 已完成。[Phase 4 CLI 报告](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a94b8cb8ba0a489faa280be45de30e34d77df512/evidence/phase4-scheduling-product/report.md)
- #67 生命周期覆盖 Linux AArch64 归档和 Cargo 安装、升级、卸载、前台 Daemon、旧数据读取与隔离冲突。实际 systemd 用户管理器完整生命周期及其他原生平台仍需验证。[Phase 8 Linux 报告](https://github.com/MCB-SMART-BOY/mcbtodo/blob/5d37211772e8fa625853b24ca275b6b67d78bf05/evidence/phase8-linux-install/report.md)
- #68 通过 `cargo test --locked -p mcbtodo --test logical_sync` 核对隔离合成 Vault 的确定性、冲突拒绝和故障恢复。最终候选需复验其他对象类型、物理传输、文件系统及断电窗口。[Phase 8 同步报告](https://github.com/MCB-SMART-BOY/mcbtodo/blob/6c36d33a4b9b270861bcd993894b40b99c8e8c3e/evidence/phase8-logical-sync/report.md)

## 原件与缺口

- 私有 `evidence/mcbtodo-linux-install-8518291-evidence.tar.gz` SHA-256 为 `002a7dc9044f74d65ef339959d1076b839c007180659c4b69c21263839b900c3`。私有 `evidence/phase3-joint-acceptance/raw-evidence.tar.zst` SHA-256 为 `407c9b2507c6c6a542b41cab4eccce236fef0a7bf2ba87dcd94dff4871454ea8`。迁移时已按原件摘要校验这两份归档。
- 私有 `evidence/` 另含 Chief 持有的 Phase 3 panes、Case 1、迁移规模、并行回归、只读预览和日历 PTY 原件，`inventory/host-reports.txt` 汇总仍可读取的项目报告。已公开的历史可能省略压缩 PTY、主机路径、环境采集和较大的性能原始输出，清单逐路径标注。
- 历史联合验收 `aa58c52f9dec07362351d7001daea7ceae0684d7` 出自 `task_46d7fbd09a71`。本机 Git 对象库和该记录的临时目录均缺失，私有 Orca 邮件保留原交付报告摘要。四个其他本机无对象的 SHA 指向合成 Case 5 子仓库中的 fixture，而其可复现材料由 `phase7-case5-fixture` 提供。
- GUI 迁移验证覆盖构建、锁定依赖与 `--help`。Wayland／X11 的真实窗口、配色、可访问性与平台安装仍需验。Linux x86_64 的本次迁移未复跑。macOS／Windows 正式候选使用原生实机验证后再更新验收索引。
