# #48 Proposal Application 验收

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application)。当前复测见[工程手册](../../docs/engineering.md)。

2026 年 11 月 27 日在原生 Linux AArch64 验收固定候选
`97e0c14f66fe08206b5bbfea93d439b488809b56`。`cargo xtask check` 共通过
751 项测试，失败、忽略均为 0。真实 CLI、MCP stdio、TUI PTY、跨 HOME Inbox
旅程和完整 sandbox smoke 均通过。独立跑了 22 项提案文件队列测试和 20 项备份恢复测试。
[平台](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/platform.log) · [退出码](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/exit-codes.tsv) · [二进制 SHA-256](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/binaries.log)

## 提交与边界

| 提交 | 用途 |
| --- | --- |
| `b612c6ad9e6980481889d3b6d3ab0dcfc078d5da` | Workflow Application 起点，也提供创建旧队列的 baseline 二进制。 |
| `883e694852390533a1da234bd6323ace97617bca` | 集成 `533188db69c61b7e791370a349e7f2fed8aa8d50` 的提案审阅绑定。 |
| `6f00e65872d28ead7167e0d5d6b3cc7d628185f3` | 集成 `dde208bdef30cc4e42736e98f4013219d7115132` 的刷新恢复和决定可用性。 |
| `97e0c14f66fe08206b5bbfea93d439b488809b56` | 固定验收候选。 |

Application 的 `ProposalCore` 负责提交、审阅、决定、Apply 和回执。`ProposalStore`
及持锁 `ProposalWriter` 约束决定前重读、持久化意图、Vault 写入和回执保存。Client
保留 `proposal::Queue` 与原有类型入口，提供版本 1 JSON、私有文件模式、独占锁、原子替换、
同步及备份接口。Apply 和备份使用同一锁顺序，先提案队列，再 Vault。Vault 写入仍检查
审阅所得 revision。CLI 提供人工确认、按 ID 拒绝和回执重放，TUI 提交人眼所见的完整
审阅记录，MCP 可查询和排队并返回原提交回执。
[Application](../../crates/application/src/proposal.rs) · [Client](../../crates/client/src/proposal.rs) · [存储规则](../../docs/storage-and-sync.md)

## 场景与证据

| 场景 | 观察结果 |
| --- | --- |
| 旧队列接续和跨 HOME Inbox | 在同一夹具中由旧 MCP 二进制创建两条待审记录，并由旧 CLI 读回。候选 CLI 列表和 MCP 重放匹配原记录及 JSON 字节。TUI 批准归档到指定 Project，保留 Inbox 条目、正文和标签，只增加预期的 Task。CLI 旧 revision 冲突时 Vault 文件字节和队列不变。随后 CLI 拒绝、重复拒绝、重复 Apply，MCP 重放保持提交回执。备份到新 HOME 后再次读回、重放并核对 Vault 文件。 [命令日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/inbox.log) · [断言](../../xtask/src/smoke/vault_journey.rs) |
| CLI 人工批准 | 完整 smoke 通过真 PTY 确认 MCP 排队的 WorkUnit 完成操作，再通过 CLI 重放 Apply 回执。核对完成 Markdown 和事件。 [命令日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/sandbox.log) · [断言](../../xtask/src/smoke.rs) |
| TUI 审阅冲突和刷新 | 六种 PTY 用例覆盖快捷键和命令、详情打开后及确认中记录被替换。过期审阅不改队列、项目 Markdown 或生成 Task。重新审阅后可按实际选择完成批准或拒绝。无效提案记录导致列表读取失败后清空旧行，修复文件并刷新后恢复 UUID 焦点。 [命令日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/sandbox.log) |
| 单写者与保存故障 | 两个真实文件 Queue 竞争批准和拒绝，同一审阅只有一个决定成功。注入 `Applying` 持久化失败时没有 Vault 写入。注入最终回执失败时，普通写入完成后保留 `Applying`，重开队列阻止重放并保留已写字节。工作流快照在发布后丢失回执，可重新审阅完成 Apply，仍只有一个相同的 revision hash。 [命令日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/fault.log) |
| `Applying` 恢复 | Inbox smoke 显式构造缺少最终回执的普通提案文件。CLI Apply 报结果不确定，MCP 重放保持提交回执。跨 HOME 恢复后重复检查队列及 Vault 字节。完整 smoke 用常规和 28×6 PTY 驱动 `Applying` 工作流快照恢复，同时验证独立的脚本授权和历史工作流。 [Inbox](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/inbox.log) · [PTY 和 sandbox](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/sandbox.log) |
| 备份恢复故障 | 20 项独立测试覆盖 portable 提案、原始源码、请求 ID、锁竞争、损坏存储和拒绝安装不合法快照。 [命令日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/backup.log) |

## 复跑

在独立、干净的候选工作树执行以下脚本。第二个参数指向 Workflow Application
验收保留的三个 `b612c6a` 原生可执行文件。也可在该 baseline 提交的独立工作树用
`cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker` 构建，
并提供其 `target/debug` 路径。脚本保存命令、原始输出和退出码于候选工作树的
`target/proposal-application-checks.*`。验证使用临时 HOME、仓库夹具和前台子进程。
[复跑脚本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/run-checks.sh) · [基线与候选二进制哈希](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/binaries.log)

```sh
bash evidence/proposal-application/run-checks.sh \
  97e0c14f66fe08206b5bbfea93d439b488809b56 \
  ../workflow-application-service/target/workflow-application-checks.3qLTUi/bin
```

| 门禁 | 结果 |
| --- | --- |
| build、agent registry、示例 Vault validate | 通过 [build](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/build.log) · [registry](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/agent.log) · [example](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/example.log) |
| workspace fmt、Clippy、全测试 | 通过 [workspace](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/workspace.log) |
| 跨版本及跨 HOME Inbox、完整 sandbox smoke | 通过 [Inbox](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/inbox.log) · [sandbox](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/sandbox.log) |
| Client 提案故障、CLI 备份恢复 | 通过 [fault](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/fault.log) · [backup](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/backup.log) |
| 候选状态及引用 | 干净，`main` 和 `origin/main` 均为 `a429008d03c11e425aaf3b9b6039a5a93baa5244`。[引用日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/refs.log) |

首轮 `68c6ab9` 的验收新增代码有一处 Rust 所有权编译错误，备份筛选条件也选中 0 项。
两处修正后在固定候选重跑全部门禁。验收过程使用本地子进程和夹具。真实 Vault、
生产服务和远端未参与验收。
[首轮编译日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/workspace-initial.log) · [首轮备份筛选日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/proposal-application/logs/backup-initial.log)
