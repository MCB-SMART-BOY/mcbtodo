# 从验证工作流到核对执行结果

夜间页表检查有两类失败。程序找到偏移错误，可能值得请 Agent 分析并由人决定是否立项。脚本根本没跑起来，就应先修运行环境。下面先用同一张图看出差别，再按需在**临时 Markdown 库**真正运行一次。只要草拟日程，直接看 [MCP 计划工具](mcp-daily.md)。

## 在源码目录验证和模拟

在 Linux 的完整核心仓库根目录操作，需要 Bash、最新 Rust stable、本机链接器及能静态链接的 C 运行时。先按[安装说明](../distro/README.md#按平台安装)把 Linux 核心 0.12.6 加入 PATH。如果只有源码，可直接按[三种输入演练](../examples/workflow/README.md)用 Cargo 运行，无需配置服务。

在当前 Bash **逐段**执行。先检查程序路径和版本，再生成示例。生成器会覆盖输出目录中同名的图、脚本和检查程序，改过 `project_id` 或其他内容时先另存。下例每次都用 `--out-dir` 指定新空目录，已改过的图请按下面的接续方法直接验证。

```bash
flow_bin=$(type -P mcbtodo) && flow_bin=$(realpath "$flow_bin") &&
  printf '核心程序 %s\n' "$flow_bin" && "$flow_bin" --version
```

如果没有找到预期程序就停下。下段直接使用生成器返回的路径，支持含空格的自定义 `CARGO_TARGET_DIR`。生成或验证失败就检查链接器与源文件，别继续发布旧图。验证和模拟借用空目录选择文件库模式，避免默认 SQLite 工作区拒绝工作流命令。

```bash
out_dir=$(mktemp -d "/tmp/workflow demo.XXXXXXXX") &&
  graph=$(cargo +stable xtask workflow-example --out-dir "$out_dir") && test -f "$graph" &&
  printf '生成的图 %s\n' "$graph" &&
  (
    set -eu
    scratch=$(mktemp -d /tmp/tmp.XXXXXXXXXX)
    trap 'rmdir -- "$scratch"' EXIT
    unset MCB_SESSION MCB_VAULT MCB_RUNTIME_DIR
    "$flow_bin" --vault "$scratch" workflow validate "$graph"
    "$flow_bin" --vault "$scratch" workflow simulate "$graph" --fixture examples/workflow/fixtures/passed.json
  )
```

先看到 `nightly-check · 8 nodes` 和摘要。验证检查图结构、类型和能力声明。模拟中 `test` 输出 `passed=true`，`judge` 走真分支，`report` 成功。输出取自文件，脚本和 Agent 都未运行。换成 `failed.json` 能看到模拟审批，`script-error.json` 会走错误处理。两者都可能得到顶层 `succeeded`，要看各步的 `outcome`。

保留这个窗口里的 `flow_bin` 和 `graph`。如果关了窗口，用 `read -r graph` 读回上面打印的绝对路径，重新核对程序后只复制上段从 `(` 到 `)` 的部分再验证，无需重建图。

## 选择动作版本

`report.create` 和 `task.create` 节点可指定 `action_version: 1`。此时发布摘要也固定所有 Action 节点的版本、输入输出类型和实现标识。当前编译器也接受仅使用这两种内建 Action 且未指定版本的定义，选用的快照封装取决于定义是否声明了动作版本。

`project.exists` 查询默认 Vault 中的项目 UUID 并输出布尔值 `exists`，`text.concat` 拼接两个字符串并输出 `text`。两者都要求显式指定 `action_version: 1`。编译和加载时会拒绝未知版本或不匹配的契约。要在 Linux 验证实际分派，在完整 Git 检出根目录执行 `env -u MCB_SESSION TMPDIR=/tmp cargo +stable xtask smoke-action-registry`。此命令为临时测试服务选用短路径，避免继承日常会话。工具会按 Cargo 返回的路径构建并定位程序。构建源码包不含这项检查的 `tests/fixtures/workflow-action-registry/observed.json`。详见[发布加载检查](storage-and-sync.md#published-workflow-compatibility)和[实际执行示例](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/tests/fixtures/workflow-action-registry/README.md)。

在 `task.create` 节点显式设置 `action_version: 2` 并重新发布，可启用本地 Task 创建的崩溃恢复。恢复会验证原始意图和 Vault 对象，确认后继续运行。

对已核实的文件库，使用 `mcbtodo workflow artifact <run-id> <step-index>` 查看 JSON receipt，其中 `observation` 为 `published` 或 `reconciled`，步骤下标从 0 开始。若对象已被编辑、移动或删除，且恢复无法确认结果，使用 `mcbtodo workflow inspect <run-id>` 查看 `outcome_unknown` 和对应的 EffectId。参见[恢复示例](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/tests/fixtures/workflow-effect-receipts/README.md)。

## 先检查环境，再授权运行

**以下会产生真实写入，仅在要实跑时继续。** 另开一个 Bash，按[准备默认工作区](daily-loop.md#准备默认工作区)新建练习目录、定义函数并运行 `notes_cli init` 和 `notes_cli serve`。两个窗口用同一核心。不要继续该页的交付示例，也不要复用个人库。

回到持有 `graph` 的窗口，按该页第二个窗口的步骤读入同一 `notes_home`，复制 `notes_env` 和 `notes_cli` 两个函数，跳过初始化。下面的 `flow` 只在这个练习目录调用已核对的核心。核对 `config`、`vault` 路径与启动窗口一致，`daemon` 正常。若 `systemd_unit` 警告，先按[服务说明](../deploy/systemd/README.md)确认前台服务路径，别为试用改动已安装的单元。

```bash
flow() { notes_env "${flow_bin:?请先核对核心程序}" "$@"; }
flow doctor --json
```

在上述诊断结果中查看 `agent_policy` 检查和配置所选的后端。检查缺失策略时显示 `skipped`，策略不可用时显示 `warning`。选择 Codex 时，`agent_codex` 会检查受保护的配置和可执行文件。协议兼容性与模型连通性由运行时探测验证。

同一命令也会预检 Bubblewrap、Bash 和 Nushell 的固定系统路径、文件所有权及执行权限。`ok` 表示该二进制通过安装预检。沙箱启动与隔离需通过实际执行验证。可选工具的 `warning` 不影响 Vault 检查或 TUI 启动。

先检查 `"$graph"`、同目录脚本和可执行文件。发布固定它们的字节，既不授权也不排队。以下只运行原始正常版本。若准备运行失败分支，先读[项目与授权条件](../examples/workflow/README.md#在隔离工作区运行)。

```bash
revision=$(flow workflow publish "$graph") &&
  printf '发布摘要 %s\n' "$revision" && flow workflow revisions
```

在列表中找到与验证时相同的摘要才继续。确认允许这个修订的 `test` 节点执行，看到 `granted: true` 后再排队。这里没有授权 `triage` 调用 Agent。

```bash
flow workflow authorize-script "$revision" test
```

先保存本次运行编号。排队后可能先看到 `pending`，不要因尚未结束再运行一遍。

```bash
run_id=$(cat /proc/sys/kernel/random/uuid) &&
  printf '运行编号 %s\n' "$run_id" &&
  flow workflow run "$revision" --run-id "$run_id"
```

若应答丢失，凭记下的编号和原库检查。重新打开终端后先恢复练习目录、函数与程序，按原值填写 `revision` 和 `run_id`。不要生成新编号。查询不到记录也不能证明操作未发生。

```bash
flow workflow inspect "$run_id"
flow workflow runs
```

核对 `id`、`revision`、`state` 和 `step_count`。若尚未结束，稍后再查。原始正常图完成后，用第 0 步的 `trace.outputs.passed` 和实际脚本输出确认检查确实通过。工作流用运行编号和步骤核对。SQLite 的 `workspace receipt` 查询的是工作区提交。

```bash
flow workflow trace "$run_id" 0
flow workflow artifact "$run_id" 0
printf '\n'
```

脚本执行需要宿主机具备可用的 Bubblewrap 和所选的 Bash 或 Nushell。授权绑定发布摘要和节点。沙箱隔离宿主 HOME 和网络。节点可以使用空能力集，或声明一项 `process.exec`，用图目录的相对路径指定一个本机 ELF。守护进程将发布时固定的 ELF 以只读方式交给脚本，并通过 `PROD_EXECUTABLE` 提供沙箱内路径。

运行详情由 `workflow inspect`、`trace`、`artifact` 和 TUI 工作流视图提供。

下文的 `mcbtodo` 表示完整命令名。**在本次练习中始终用 `flow` 代替开头的 `mcbtodo`**，即使查记录也要沿用原库。

守护进程重启后，已经开始且无法核对结果的副作用进入 `outcome_unknown`。操作者核对外部效果后，可运行 `mcbtodo workflow resolve <run-id> --outcome completed|failed|not-started --note "核对依据"` 记录一次性审计结论。该操作不把运行改写为普通成功/失败、不生成步骤证据、不触发依赖工作流。若确认未启动且要重试，请单独提交新的运行。失败分析可接入本机 Agent。 [Agent 适配器](agent-adapter.md)

## 可选的定时与依赖触发

仅在需要时执行。下面真的会在练习库创建东京时间每晚 23 点的调度。不要在临近触发时做短时试验。先记下规则编号。应答不明时按原编号查规则，不要新建另一条。

```bash
schedule_id=$(cat /proc/sys/kernel/random/uuid) &&
  printf '调度编号 %s\n' "$schedule_id" &&
  flow workflow schedule cron "$revision" '0 23 * * *' \
    --zone Asia/Tokyo --missed run-once --id "$schedule_id"
```

核对 `trigger.timezone`、`missed.policy` 和 `enabled`。试完就停用，再查一次，应为 `enabled=false`。已有排队记录仍会保留。

```bash
flow workflow schedule inspect "$schedule_id"
flow workflow schedule disable "$schedule_id"
flow workflow schedule inspect "$schedule_id"
flow workflow runs
flow notifications
```

**结束练习**时，即使跳过了定时，也建议执行 `flow workflow revoke-script "$revision" test`，核对 `granted` 为 `false`，再在服务窗口按 Ctrl+C。撤权只影响以后的调用。

`mcbtodo workflow schedule dependency <下游发布摘要> <上游发布摘要> [--id UUID]` 为上游之后的每次成功排队一个下游运行。同一规则和上游运行 UUID 只处理一次。`workflow inspect` 的 `source_run_id` 指向触发该运行的上游，`workflow schedule disable` 停止后续触发，已排队的运行继续保留。

每个上游版本最多有 16 条启用的依赖规则。级联最多延伸 8 层，每个根运行最多产生 128 个下游运行，同一链路内不会再次访问已经运行过的版本。`workflow schedule inspect` 的 `cascade_skipped` 统计被这些级联保护跳过的次数。

`mcbtodo workflow schedule work-unit-completed <发布摘要> <WorkUnit UUID> [--id UUID]` 订阅默认 Vault 中指定 WorkUnit 的后续完成事件。规则以注册时读取的最后一个已提交事件为起点，使用相同 `--id` 重试会保留原起点。

守护进程重启后继续读取，即使事件在离线期间写入。在保留的运行数据库中，每条规则对每个事件 UUID 最多排队一次，`workflow inspect` 的 `source_event_id` 指向原始事件 UUID。已有历史事件、手动编辑 Markdown 状态和对已完成节点补证据均不会触发此规则。禁用规则后，已排队的运行继续保留。

## 查看通知和审批

`mcbtodo notifications` 以 JSON 返回持久化的工作流终态通知，最新记录优先。`mcbtodo notifications --reminders` 查询提醒 Inbox，记录含 `created_at`（入 Inbox 时间），不代表系统桌面通知已经送达。用上一页的 `next_before` 作为 `--before UUID` 继续查询。桌面通知不可用时仍可查询这些记录。

桌面 helper 失败会按有界指数退避重试最多五次，重启会恢复进行中的投递。进程可能在 helper 已显示通知、但成功状态尚未落盘时崩溃，因此这种极少数窗口按至少一次语义处理，可能重复。停机超过 24 小时的旧 occurrence 不会自动补发。

审批前先执行 `mcbtodo workflow inspect <run-id>`，阅读等待节点 `current_node` 和完整的 `detail`。确认后，从**同一次**输出复制 `approval_review`，运行 `mcbtodo workflow approve <run-id> <node> --review <value>`。

如果内容已刷新，重新检查并审阅后再批准。自动化集成也须把审批凭据和实际展示的详情一起保存。升级时请同时更新 CLI、TUI 和 Daemon。`workflow reject` 用法保持不变，已有运行记录可直接检查。

## 槽位、取消与重启

Daemon 默认使用一个 Worker 槽。在 TUI 设置的 Daemon 分组中可以选择
1 到 4 个槽，重启 Daemon 后生效。启动参数 `--worker-slots` 优先于保存的设置。

如需用两个槽位试验，请在第一个窗口停止原服务后，用同一练习库的 `notes_cli serve --worker-slots 2` 重新启动。

槽位已占满时，后续 Script 和 Agent 工作保持 `pending`，不会提前领取 Attempt
或消耗 Agent 预算。Daemon 内部 Scheduler 以有界轮转在 Host、Script 和 Agent
之间选择，只有可确定推进的 Host 工作可以在满槽时继续。每个 Worker 的取消和
监督彼此隔离。Daemon 重启后，已经 Started 的执行仍按 `outcome_unknown` 恢复，
尚未领取的工作继续保留。多槽能力是本地有界并发，不代表已经提供通用的跨资源
调度器。

## Agent 提案如何审阅

工作流快照、Inbox 分流和图变更各有独立的版本检查。接入细节见 [Agent 适配器](agent-adapter.md)。

将 `mcbtodo mcp serve` 配置为本机 stdio 服务。支持 `2026-07-28` 的逐请求元数据，以及 `2025-11-25`、`2025-06-18` 的初始化握手。默认可读取、预览与提交提案。仅在受信任的 Linux 默认工作区连接上按需加 `--allow-daily-writes`，这会开放无需逐项审批的直接日常写入。见[配置与边界](mcp-daily.md)。

用 TUI 或 `mcbtodo proposal show <UUID>` 查看提案，CLI 用 `mcbtodo proposal apply <UUID>` 交互批准，或用 `mcbtodo proposal reject <UUID>` 拒绝。

MCP 可读取 Project、Task、WorkUnit、Inbox 和日期范围内的日历投影。

Inbox 查询返回捕获时间、标签、Project 分配及当前 revision。MCP 还可提议捕获 Task、把 Inbox 条目转换为指定 Project 下的 Task、完成 WorkUnit、创建时间块、设置或清除 Project/Task/WorkUnit 的日期截止日、为 Task/WorkUnit 创建一次性或周期提醒、批量调整 WorkUnit 依赖图，以及提交工作流快照供人工审核。

工作流工具接收 YAML `graph` 和以标准 Base64 编码的 `sources` 映射。重用相同 `request_id` 与相同输入会返回原提案。TUI 审核页展示图、文本源码及源码 SHA-256/字节数。二进制源码以摘要和长度标识。

批准只发布不可变 revision，不授权也不执行脚本，授权和运行仍使用独立命令。提案进入 `applying` 后可对内容寻址的工作流发布安全重试。

Inbox 分流提案使用 `list_inbox` 提供的条目 revision，并在人工审批时保留来源条目及其捕获内容。生成 Task 使用稳定 ID，过期修订会被拒绝。截止日和提醒提案必须附带 `list_projects`、`list_tasks` 或 `list_work_units` 返回的当前 revision。提交和批准时都会检查，过期提案不会覆盖修改。提醒由人工审批后才写入 Vault。

Graph Diff 批准时重新校验审核过的修订、UUID 和候选 DAG，在 Linux 上一次发布整批 WorkUnit。若发布后无法确认结果，提案会停留在 `applying`，需要人工核对。项目内 `units/` 使用平铺的常规文件布局，项目目录中的 `.mcbtodo-graph-*` 暂存目录由 Vault 保留。

[返回文档目录](README.md)
