<a name="published-workflow-history-fixture"></a>
# 待审核时重启，工作流还能从原步骤继续吗

第一步完成、工作流停在 `review` 时，测试重启服务，再审核、完成工作并恢复备份。它检验当前程序能否读取这一份历史修订，无需另行构建旧程序。

在 Linux 完整 Git 检出的根目录运行，需要 [Rust stable 和构建工具](../../../CONTRIBUTING.md#在本地运行)。命令自行构建核心，在临时 HOME 里用 [Markdown 样本](../vault/)启动服务。

```sh
env -u MCB_SESSION TMPDIR=/tmp cargo xtask smoke-workflow-history
```

最后应看到 `preserved its run, WorkUnit Evidence, completion and proposal`。按[测试顺序](../../../xtask/src/smoke/workflow_history.rs)可以把故障定位到以下三段。

1. **核对发布。** [草稿](graph.yaml)重复发布得到同一份[快照](8d5ddf699a28efec6810f26b71b2aa6cb0b665d0b8be6dbcf3a60b5f750465a9.json)。临时副本多出一个空格后，发布与绑定都应失败。若报 `invalid historical snapshot`，先在干净检出核对内容摘要与文件名，保留原件。
2. **从原审核点继续。** 对照 [observed.json](observed.json) 的 `waiting` 与首条步骤。重启不能重做第一步或跳过审核。审核后六条记录须一致。已跳过的步骤 2 不能作为完成证据，步骤 5 的[报告](artifact.txt)可以。
3. **恢复到另一个 HOME。** 比较原修订、工作文档、完整的完成事件、待处理的 MCP 提案和运行结果。原样提交同一提案和运行编号不会重复执行。

这里覆盖获批分支及其跳过的节点。要验证新动作或写入中断，分别看[动作版本](../workflow-action-registry/README.md)和[任务创建回执](../workflow-effect-receipts/README.md)。其他历史图、外部 Worker 与 Agent 的结果需要单独验证。

## 历史样本的生成记录

以下保留当时的采集说明，其中构建命令对应记录中的旧提交。

This fixture captures the output of the unmodified CLI and Daemon built with
`cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker` at
`a429008d03c11e425aaf3b9b6039a5a93baa5244`. The graph uses the Sv39 mapping
WorkUnit `30000000-0000-4000-8000-000000000002` in a temporary copy of the
[repository Vault fixture](../vault). All inputs and outputs originate in
this repository and its disposable test workspace.

- `graph.yaml` is the original draft. The file named after the publication
  SHA-256 is the exact snapshot written by the baseline CLI.
- `observed.json` records the waiting approval with one step already
  committed, the terminal run and all six indexed trace responses, one
  completion journal record, and a pending MCP deadline proposal for the
  same WorkUnit. The capture omits the generated event UUID, device UUID
  and event timestamp. The regression compares the full generated journal
  across backup and restore, including those three fields.
- `artifact.txt` contains the exact report bytes used as Evidence at step
  index 5. The mapping WorkUnit points to the workflow revision and the
  Evidence refers to its run UUID and that index.
