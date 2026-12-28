# Case 4 离线研究工作流

[实验](graph.yaml)对四个整数求平方和。结果为 30 时，工作流生成报告，请测试用 Agent 分析，再等人决定是否创建后续任务。改用[三个整数](invalid-config.json)，结果为 14，应该在校验阶段改走诊断分支。**两条路径的运行都能成功结束，只有批准的有效结果会新增任务。**

在 Linux 完整 Git 检出的根目录运行。需要 [Rust stable 和构建工具](../../../CONTRIBUTING.md#在本地运行)、Bubblewrap、可用的用户命名空间与 Nushell。离线运行还需事先缓存锁文件里的依赖。

```sh
(
  set -eu
  out=$(mktemp -d /tmp/mcb-case4.XXXXXXXX)
  printf '演练记录保留在 %s/run\n' "$out"
  env -u MCB_SESSION TMPDIR=/tmp cargo xtask smoke-workflow-case4 --out-dir "$out/run"
  cmp "$out/run/build-1/manifest.json" "$out/run/build-2/manifest.json"
)
```

应看到 `Case 4: both rebuilds match` 和[基准摘要](baseline-manifest.sha256)，最后的 `cmp` 成功时不输出内容。在打印的目录里打开 `build-1/processes.ndjson`。检查 `approved` 和 `duplicate` 两条记录的 `vault_markdown_added`，首次批准为 1，再次提交为 0。新增的文档在 `build-1/followup.md`。若失败，保留目录，先查失败轮次的进程记录与服务错误输出。重试时重新运行整段，`--out-dir` 要求父目录已存在、目标目录尚未创建。

[测试程序](../../../xtask/src/smoke/workflow_case4.rs)用仓库内合成数据，在两个独立临时 HOME 和 Markdown 样本库中各跑一次。脚本能力范围为空，通过授权后由真实 Worker 与 Bubblewrap 执行。Agent 通过本地 Unix 套接字收到报告并返回[固定答复](agent-response.json)，不连接外部模型。测试程序负责启动和回收服务，并模拟人工审核。

| 阶段 | 可观察断言 |
| --- | --- |
| 读取固定配置 | `read` 从发布快照中的标量 JSON 读取样本数及 `as_of`。Runner 校验快照 SHA-256 后删除草稿和脚本源，再启动 Daemon。 |
| 沙箱执行实验脚本 | `experiment` 输出整数平方的紧凑 JSON `[1,4,9,16]`，Worker stdout 持久化。 |
| 校验结果 | `validate` 校验向量与整数和 30。另一份配置将样本数改为 3，输出 `[1,4,9]`，总和 14，经 `invalid` 留下诊断，跳过正常报告、分析、审批和 Task。 |
| 生成报告 | `report.create@1` 输出 `report.md` 的精确字节，读取时比对 History 中的媒体类型、字节数及 SHA-256。 |
| Agent 分析 | Unix 请求只传递报告文本，原始请求与合成答复进入 `agent-*.json`。History 中 `analyze` 的结构化输出与答复一致。 |
| 人工审核 | Runner 通过 `workflow approve/reject` 模拟人工决定。审批前、拒绝后、旧 revision 凭据被拒后及等待状态重启后，Vault Markdown 字节完全相等，Task 目录无暂存稿。相同 Run ID 尝试换 revision 返回参数冲突。 |
| 一次性创建后续 Task | `task.create@2` 的 EffectReceipt 关联 Run 的 `followup` step、Effect ID、Task UUID、Project UUID 和 Markdown SHA-256。仅新增一份 Task；再次重启、提交两次相同 Run ID 和重复审批后无第二次发布，原回执逐字节一致。 |

固定时间同时作为 `config.as_of` 和 `workflow run --at` 的输入。运行编号由场景、该时间和配置文件原始字节派生。测试用修订、运行编号、节点与历史位置为 v1 记录生成实例键。

复核两次运行时，比较 `build-1/manifest.json` 与 `build-2/manifest.json` 中的逻辑轨迹、报告及脚本日志摘要、任务编号和文档摘要。原始回执还保存每次尝试的 UUID 和宿主记录时间，因此只在同一次运行中比较原始回执字节。

若要在写入过程中主动中断服务，再按[任务创建回执](../workflow-effect-receipts/README.md)运行 `cargo xtask smoke-effect-receipts`。任务已被移动、修改或删除而无法核实时，结果应保持 `outcome_unknown`，保留原有步骤，不自动补写。

## 联合 SHA 接线

早期[跨版本验收计划](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/tests/fixtures/workflow-case4/README.md#联合-sha-接线)保留在原标签。这里的基线使用 v1 工作流定义、v2 发布快照中的动作注册表、Unix Agent 协议和 CLI 审批。它能证明同一运行重复提交没有新增第二份任务。

对照另一个版本时，保留原始输入、修订号及两次生成的清单，在新目录独立运行。按逻辑步骤核对历史、报告摘要、目标项目和创建回执。步骤编号变化时，不能仅用序号判断结果相等。新接口的审批和重试还需单独验证。
