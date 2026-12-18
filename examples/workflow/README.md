# 复现一次夜间检查

在仓库根目录生成 Rust 页表检查程序。先模拟三种情况。模拟器从文件取得外部步骤结果，不会实际运行 Agent。

```sh
cargo xtask workflow-example
cargo run --locked -- workflow validate target/examples/workflow/graph.yaml
cargo run --locked -- workflow simulate target/examples/workflow/graph.yaml --fixture examples/workflow/fixtures/passed.json
cargo run --locked -- workflow simulate target/examples/workflow/graph.yaml --fixture examples/workflow/fixtures/failed.json
cargo run --locked -- workflow simulate target/examples/workflow/graph.yaml --fixture examples/workflow/fixtures/script-error.json
```

| 输入文件 | 预期分支 |
| --- | --- |
| `passed.json` | 检查通过，直接生成报告 |
| `failed.json` | 程序运行成功但发现问题，进入分析和人工审批 |
| `script-error.json` | 执行程序本身失败，进入显式错误处理 |

先看每个节点的输入、输出、结果和原因。第二行与第三行区分业务结果和执行错误。命令会读取脚本与 ELF，但外部动作的结果取自样例。

<a id="definition-schema"></a>

## 修改图定义前检查什么

- `mcbtodo.workflow/v1` 要求 `id`、`name`、`entry` 和 `nodes`。`edges`、`bindings`、`literals` 与工作流级 `capabilities` 可为空。控制图无环，所有节点都能从入口到达。
- 脚本和 Agent 节点声明 `boolean`、`integer`（有符号 64 位）或 `string` 字段。每个输入恰有一个值。用常量直接赋值，或绑定到每条到达路径都能提供的上游成功输出。
- 条件把 `value` 与 `equals` 比较，必须有 `"true"` 和 `"false"` 两条边。审批对应 `approved` 和 `rejected`。动作、脚本和 Agent 对应默认的 `success` 与可选的 `failure`。`report.create` 接收 `summary`。`task.create` 需要 `project_id` 和 `title`。
- 脚本声明解释器、相对源路径、正超时与能力。整张图的声明等于各脚本和 `agent.invoke` 的作用域并集。每个脚本最多一次 `process.exec`，指定相对图目录的本机静态 ELF。Daemon 按节点和发布摘要核对授权，通过 `PROD_EXECUTABLE` 暴露只读副本。草稿中脚本和可执行文件合计至多 2 MiB，其中脚本至多 1 MiB。
- `mcbtodo.workflow-fixture/v1` 将节点 ID 映射到 `succeeded`、`failed`、`approved` 或 `rejected`。条件按类型求值。其余活跃节点都要指定结果，失败须有消息。跳过节点若提供了结果，也会检查其契约。
- 合流点按拓扑顺序等待所有活跃分支。没有错误处理边的失败会阻塞后继。有错误处理边时只激活处理分支，正常成功边关闭。

## 在隔离工作区运行

按[工作流指南](../../docs/workflows.md)发布并授权 `test` 节点。要构建带偏移错误的独立版本，运行 `cargo xtask workflow-example --inject-failure --out-dir target/examples/workflow-fail`。发布前将生成图中 `followup` 的 `project_id` 常量换为测试用户默认库里存在的 Project UUID。

[Agent 适配器](../../docs/agent-adapter.md)说明提供方授权。Linux 上的隔离演练需要 Bubblewrap 和 Nushell，会将 `tests/fixtures/vault/` 的 Rust OS 样例复制到临时工作区，使用确定性的测试适配器验证两个发布版本。

<a id="acceptance-coverage"></a>

## 十二步验收对照

```sh
cargo build --release --locked --workspace --bin mcb --bin mcbtodo --bin mcbtodo-daemon --bin mcbtodo-worker
cargo xtask smoke
cargo xtask smoke --sandbox
```

下表保留[设计书第 23 节](../../docs/design.md#23-一个贯穿全系统的端到端验收案例)对应的逐步断言及人工验证范围。

| Step | Smoke coverage |
| --- | --- |
| 1 | Calendar queries find the Rust OS activity period and deadline on their fixture dates with `busy: false`. |
| 2 | MCP lists the project and submits four WorkUnits with estimates and acceptance checklists. |
| 3 | Graph Diff checks both parallel branches and their join. TUI approval publishes all four WorkUnits. Rejected and stale proposals leave the WorkUnits absent. |
| 4 | The TUI creates the mapping TimeBlock. The calendar query checks the busy 09:00–11:00 Asia/Shanghai entry on November 20, 2026. |
| 5 | The CLI starts a timer for the mapping WorkUnit. The TUI reads its running state, then exits. The same session accrues time before the CLI pauses it. |
| 6 | The sandbox path binds the published workflow to the Test WorkUnit and verifies refusal before script authorization. Editing the draft in Helix is manual. |
| 7 | The smoke inspects the daily 23:00 Asia/Tokyo Cron rule and its `run_once` policy. The sandbox path removes the draft executable after publishing to verify that the Worker uses the pinned snapshot supplied by the Daemon. |
| 8 | A near-term one-time schedule runs the pinned check in the sandbox and the smoke reads the passing TestResult and captured log. The nightly Cron assertion checks configuration without waiting for its due time. |
| 9 | The injected failure produces a failed TestResult and log. The mock adapter receives only the diagnostic summary and returns a follow-up title. The smoke checks denial without an Agent grant and compares the fixture source and Test WorkUnit bytes before and after both review outcomes. |
| 10 | The reopened TUI shows the TimeBlock, the blocked Test WorkUnit in Graph, and the failed Workflow trace. It rejects one follow-up and approves another. Step 3 also exercises the AI proposal panel. |
| 11 | Explicit completion links the passing step from the bound revision and records one completion event with that Evidence. The failed step comes from a separate publication and remains queryable after backup and restore. The focus report checks the mapping session's paused duration in JSON and its WorkUnit in Markdown. |
| 12 | The smoke kills the daemon after a sandbox-local marker is written and before a step is recorded. Restart and retry with the same run ID both preserve `outcome_unknown` and zero recorded steps. |
