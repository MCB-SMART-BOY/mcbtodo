# 复现一次夜间检查

页表测试发现地址偏移错误，和测试程序根本没有跑起来，值班人要做的事不同。用同一张八节点图重放三种输入，看看哪一条路会请人决定是否创建后续工作。整个模拟不启动服务、不运行脚本或 Agent，也不创建任务。

## 先模拟，再看哪一步需要人

需要 Linux、Bash、最新 Rust stable 及可静态链接本机 ELF 的系统工具链。请在**完整检出**的仓库根目录执行，首次构建需要取得依赖。发布用的精简源码包不含全部验收材料。生成器会覆盖目标目录的图、脚本和检查程序，包括手改的 `project_id`。下面每次都新建一个目录，保留打印的图路径即可重读。不要把输出写回 `examples/workflow` 源目录。

`--vault` 指向一个临时空目录，让已有 SQLite 默认库的读者也能使用文件库的工作流命令。模拟结束后仅移除这个空目录。

```bash
(
  set -eu
  out_dir=$(mktemp -d "/tmp/workflow demo.XXXXXXXX")
  graph=$(cargo +stable xtask workflow-example --out-dir "$out_dir")
  test -f "$graph"
  printf '生成的图 %s\n' "$graph"
  scratch=$(mktemp -d /tmp/tmp.XXXXXXXXXX)
  trap 'rmdir -- "$scratch"' EXIT
  unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR
  cli() { cargo +stable run --locked -p mcbtodo --bin mcbtodo -- --vault "$scratch" workflow "$@"; }
  cli validate "$graph"
  for case_name in passed failed script-error; do
    cli simulate "$graph" --fixture "examples/workflow/fixtures/$case_name.json"
  done
)
```

验证成功时先看到 `nightly-check · 8 nodes` 和修订摘要。接着比较 JSON 的 `steps`，三次顶层 `status` 都可以是 `succeeded`，表示图处理了对应情形。判断测试本身要看第一步的 `outcome` 和 `outputs.passed`。

| 输入文件 | 沿哪条分支检查 |
| --- | --- |
| [passed.json](fixtures/passed.json) | `test` 成功，`passed=true`，`judge` 走真分支，`report` 生成报告 |
| [failed.json](fixtures/failed.json) | `test` 成功但 `passed=false`，经 `triage` 到 `approve`。输入文件模拟了批准，因此 `followup` 被选中 |
| [script-error.json](fixtures/script-error.json) | `test` 的 `outcome=failure`，跳过判定和审批，走 `script_error` |

若静态链接失败，先核对本机 Rust 目标、链接器和 C 运行时的静态库。若找不到图，检查生成命令是否成功，沿用它打印的绝对路径，保留引号。设置了 `CARGO_TARGET_DIR` 时尤其不要从默认目录找旧图。只复制 YAML 会缺少同目录的 `page-table-check` 和 `scripts/check.nu`。

<a id="definition-schema"></a>

## 修改图定义前检查什么

- `mcbtodo.workflow/v1` 要求 `id`、`name`、`entry` 和 `nodes`。`edges`、`bindings`、`literals` 与工作流级 `capabilities` 可为空。控制图无环，所有节点都能从入口到达。
- 脚本和 Agent 节点声明 `boolean`、`integer`（有符号 64 位）或 `string` 字段。每个输入恰有一个值。用常量直接赋值，或绑定到每条到达路径都能提供的上游成功输出。
- 条件把 `value` 与 `equals` 比较，必须有 `"true"` 和 `"false"` 两条边。审批对应 `approved` 和 `rejected`。动作、脚本和 Agent 对应默认的 `success` 与可选的 `failure`。`report.create` 接收 `summary`。`task.create` 需要 `project_id` 和 `title`。
- 脚本声明解释器、相对源路径、正超时与能力。整张图的声明等于各脚本和 `agent.invoke` 的作用域并集。每个脚本最多一次 `process.exec`，指定相对图目录的本机静态 ELF。Daemon 按节点和发布摘要核对授权，通过 `PROD_EXECUTABLE` 暴露只读副本。草稿中脚本和可执行文件合计至多 2 MiB，其中脚本至多 1 MiB。
- `mcbtodo.workflow-fixture/v1` 将节点 ID 映射到 `succeeded`、`failed`、`approved` 或 `rejected`。条件按类型求值。其余活跃节点都要指定结果，失败须有消息。跳过节点若提供了结果，也会检查其契约。
- 合流点按拓扑顺序等待所有活跃分支。没有错误处理边的失败会阻塞后继。有错误处理边时只激活处理分支，正常成功边关闭。

## 在隔离工作区运行

上面的子 Shell 退出后不会留下变量。要真的运行，按[工作流指南](../../docs/workflows.md#在源码目录验证和模拟)在另一个临时文件库准备图，逐次决定是否发布、授权和排队。请先读[图定义](graph.yaml)、[检查脚本](scripts/check.nu)和[页表程序](page_table.rs)。

要另外生成带偏移错误的版本，先用 `fail_dir=$(mktemp -d)` 取得空目录，成功后才执行 `cargo +stable xtask workflow-example --inject-failure --out-dir "$fail_dir"`。使用它打印的新图路径。真实失败分支还需要独立的 Agent 授权，审批通过会在指定项目创建工作。先把生成图里 `followup` 的 `project_id` 改为练习库中已有项目的 UUID，重新验证，别重跑生成器覆盖修改。仅想看审批路径，使用上面的 `failed.json` 即可。

[Agent 适配器](../../docs/agent-adapter.md)说明提供方授权。Linux 上的隔离演练需要 Bubblewrap 和 Nushell，会将 `tests/fixtures/vault/` 的 Rust OS 样例复制到临时工作区，使用确定性的测试适配器验证两个发布版本。

<a id="acceptance-coverage"></a>

## 十二步验收对照

以下为维护者的完整验收。请从 Git 完整检出运行，预留编译时间，先用 `cargo +stable xtask smoke --list` 查看旅程。

```sh
cargo +stable build --release --locked -p mcbtodo --bin mcbtodo
env -u MCB_SESSION TMPDIR=/tmp cargo +stable xtask smoke
env -u MCB_SESSION TMPDIR=/tmp cargo +stable xtask smoke --sandbox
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
