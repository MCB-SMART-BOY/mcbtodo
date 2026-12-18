# Case 4 离线研究工作流

在 Linux 上用本机 Cargo 缓存、Bubblewrap 和 Nushell 复跑。工作流各阶段使用仓库内合成数据。

```sh
cargo build --locked --offline -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker \
  --features mcbtodo-daemon/effect-crash-test
cargo xtask smoke-workflow-case4 --bin-dir target/debug --out-dir target/case4-run
(ulimit -c 0; env -u DBUS_SESSION_BUS_ADDRESS -u MCBTODO_TEST_EFFECT_CRASH \
  cargo xtask smoke-effect-receipts --bin-dir target/debug)
```

`--out-dir` 指向一个尚不存在的目录，父目录须存在。每次执行从独立临时
HOME 和 Vault 重建两遍。脚本能力范围为空，通过授权后由真实 Worker 与
Bubblewrap 执行。Agent 使用仓库的 Unix socket 协议与进程内测试对端，
使用固定答复。Daemon 由复跑器直接启动、停止并回收。

| 阶段 | 可观察断言 |
| --- | --- |
| 读取固定配置 | `read` 从发布快照中的标量 JSON 读取样本数及 `as_of`。Runner 校验快照 SHA-256 后删除草稿和脚本源，再启动 Daemon。 |
| 沙箱执行实验脚本 | `experiment` 输出整数平方的紧凑 JSON `[1,4,9,16]`，Worker stdout 持久化。 |
| 校验结果 | `validate` 校验向量与整数和 30。另一份配置将样本数改为 3，输出 `[1,4,9]`，总和 14，经 `invalid` 留下诊断，跳过正常报告、分析、审批和 Task。 |
| 生成报告 | `report.create@1` 输出 `report.md` 的精确字节，读取时比对 History 中的媒体类型、字节数及 SHA-256。 |
| Agent 分析 | Unix 请求只传递报告文本，原始请求与合成答复进入 `agent-*.json`。History 中 `analyze` 的结构化输出与答复一致。 |
| 人工审核 | Runner 通过 `workflow approve/reject` 模拟人工决定。审批前、拒绝后、旧 revision 凭据被拒后及等待状态重启后，Vault Markdown 字节完全相等，Task 目录无暂存稿。相同 Run ID 尝试换 revision 返回参数冲突。 |
| 一次性创建后续 Task | `task.create@2` 的 EffectReceipt 关联 Run 的 `followup` step、Effect ID、Task UUID、Project UUID 和 Markdown SHA-256。仅新增一份 Task；再次重启、提交两次相同 Run ID 和重复审批后无第二次发布，原回执逐字节一致。 |

固定时间同时作为 `config.as_of` 和 `workflow run --at` 输入。Run ID
由场景、该时间和配置文件原始字节派生。实例键由 revision、Run ID、
节点与 History 位置派生，是 fixture 对 v1 记录的投影。两份 manifest
比较完整逻辑轨迹、报告及脚本日志摘要、稳定 Task 身份和文档字节哈希，
并校验 `baseline-manifest.sha256`。原始 receipt 另存物理 Attempt UUID
和宿主记录时间，同一次运行的重复读取校验原始字节。

同一个恢复边界用现有 EffectReceipt smoke 注入发布中断。其冲突场景
在 Task 已移动、修改或删除等证据不足时保持 `outcome_unknown`、
保留原 History 前缀、杜绝自动补写或重放。权威断言和故障点见
[EffectReceipt fixture](../workflow-effect-receipts/README.md)。

## 联合 SHA 接线

在联合 SHA 上先运行上述命令，再用同一输入走新增的公开入口。
每个新增入口记录完整 SHA、命令、原始退出码、History、产物摘要和真实
副作用观察。

| 关联任务 | 接线与验收 |
| --- | --- |
| `task_59532f0be1f4` | 用 Workflow v2 查询和类型化数据路径承载 `config.json` 与 `invalid-config.json`，把数组和校验布尔值作为节点输出，沿用数值和报告断言。用历史 `workflow trace/artifact` 读取 v1 固定 revision，再以 v2 自身的实例键与 revision 复跑两遍并比对。v2 步序变化时按逻辑实例取证。 |
| `task_1329945cae34` | 用 `report.md` 的原始 SHA-256 和来源 Run/节点作为新版 Agent 输入，将 `agent-response.json` 的标题映射到结构化结果或待审批变更。记录所审阅的 revision 与目标 Project，测试旧审阅拒绝、重启后的待审复核和同一请求键重投。将最终 Task UUID、文档哈希和 receipt 对应回原报告。 |

基线使用 v1 定义、v2 发布快照中的 Action Registry、现有 Unix Agent
协议和 CLI 审批。Workflow v2 对象端口与持久 NodeInstance、Agent
Job/Context/ChangeSet 的接续由联合候选验证。联合验证时保留此基线
manifest 和原 revision，独立保存 v2 的初次证据。
