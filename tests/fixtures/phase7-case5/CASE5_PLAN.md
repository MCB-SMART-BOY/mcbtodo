# §18 Case 5 & Phase 7 离线合成验收实测计划

本计划对应重构路线图 **§10（关系图与项目上下文系统）**、**§11（Agent Job / Context Assembly / 统一 ChangeSet）**、**Phase 7（Context & Agent）** 与 **§18 Case 5（代码项目管理）**，基于固定基线提交 `8518291289b79f4d3c6bf3c532b9f57cc331598a` 编制。

所有步骤严格离线执行：仅使用临时 `HOME`、临时 Vault、真实本地 Git 仓库与离线合成 JSON/MCP 响应，禁止访问真实 GitHub/网络服务、真实用户 Vault 与任何凭据。

---

## 1. 合成样本实体与隔离设计

| 实体 | 稳定标识 (`EntityRef`) | 所属 Project | 角色与来源标识 |
| --- | --- | --- | --- |
| Target Project A | `project:70000000-0000-4000-8000-000000000001` | 自身 (`atlas-cache`) | Case 5 目标代码项目，含共享关键词 `retry-backoff`、`eviction-window`。 |
| Isolated Project B | `project:70000000-0000-4000-8000-000000000002` | 自身 (`boreal-ledger`) | 隔离无关项目，含相同关键词及外发检测标记 `MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C`。 |
| WorkItem A1（目标） | `work_item:71000000-0000-4000-8000-000000000001` | Project A | 初始 `todo`/`ready`（前置 A2 已 `completed`），原始 revision `4d809881…`。 |
| WorkItem A2（已完成前置） | `work_item:71000000-0000-4000-8000-000000000002` | Project A | `completed`，保障 A1 初始 `ready`。 |
| WorkItem A3（阻塞后继） | `work_item:71000000-0000-4000-8000-000000000003` | Project A | 依赖 A1，初始 `blocked`；Step 6 批准更新 A1 为 `completed` 后翻转为 `ready`。 |
| WorkItem B1 / B2 | `work_item:72000000-...-0001` / `0002` | Project B | 共享 `retry-backoff`，含 `MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C`。 |
| WorkItem U1（未归属） | `work_item:73000000-0000-4000-8000-000000000001` | `null` | 共享 `retry-backoff`，含 `MCBTODO_SYNTHETIC_EGRESS_CANARY_UNASSIGNED_4D2E8B`。 |
| Git Repo A（真实本地 Git） | `git:mcbtodo-fixture/atlas-cache@db50d2f6960b7b49e347876e714a51da5d2aaae2` | Project A | 含 2 个确定性本地提交（基线 `8f5c0d15…` → 目标 `db50d2f6…`），小文件 `src/retry_backoff.rs`、`tests/retry_backoff_test.rs`。 |
| Git Repo B（真实本地 Git） | `git:mcbtodo-fixture/boreal-ledger@dab309321bb6a3f875a1dff3310193934ab68b6b` | Project B | 含共享关键词与 `MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C`。 |
| GitHub Issue #142（离线响应） | `github:mcbtodo-fixture/atlas-cache#142` | Project A | `providers/github/issue-142.json`，显式指向 `db50d2f6…`、`src/retry_backoff.rs` 与 A1。 |
| GitHub Issue #88（离线响应） | `github:mcbtodo-fixture/boreal-ledger#88` | Project B | `providers/github/issue-88-boreal.json`，共享关键词 + Boreal canary。 |
| MCP 资源（离线响应） | `mcp://atlas-context/docs/retry-backoff-spec.md` | Project A | `providers/mcp/resource-atlas-spec.json`，与 Project B 资源 `mcp://boreal-context/docs/retry-backoff-ledger.md` 隔离。 |

> **下游接入边界**：本任务仅交付测试样本、离线校验器与验收报告；后续 `task_a2670d21ce63`、`task_33e775351ffa`、`task_757d0bd496aa` 将从正式 Phase 6 后继提交接入 Context Graph、Provider、AgentJob、Context Assembly 与统一 ChangeSet 实现，并直接消费本样本包重放。

---

## 2. Case 5 逐步实测计划（产品入口接线位置与可观察状态）

### Step 1：读取 GitHub Issue

- **动作**：通过离线 GitHub ContextProvider 读取 `github:mcbtodo-fixture/atlas-cache#142`（对应 `providers/github/issue-142.json`），校验来源标识、Project A 归属与原始字节摘要 `9b8a47f7…`。
- **产品入口接线位置**：
  - **基线 `8518291` 现有边界**：`crates/ports/src/lib.rs`（端口层）与 `apps/mcbtodo/src/main.rs` 尚无 `ContextProvider` / GitHub 入口。
  - **Phase 7 目标接线**：`crates/context`（或 `crates/application/src/context/`）定义 `ContextProvider::resolve(&EntityRef)` 与 `GitHubContextProvider`（测试/离线模式注入本地 HTTP/文件回放传输，不访问真实 GitHub）；由 CLI (`apps/mcbtodo/src/main.rs` 新增 `context resolve/search`) 与 Daemon IPC (`apps/mcbtodo-daemon/src/server.rs`) 暴露。
- **可观察状态**：
  - 返回规范化 `ContextItem`：`entity_ref = {kind: "github_issue", id: "github:mcbtodo-fixture/atlas-cache#142"}`、`project_scope = 70000000-0000-4000-8000-000000000001`、标题与正文中解析出目标 commit `db50d2f6…` 和路径 `src/retry_backoff.rs`。
  - Vault 目录树 SHA-256 保持 `fc7cd3b2d48c3aed75e336f59544418ff0eaa0316c9b37be95e0ec430643fa4f` 不变（零写入）。

### Step 2：关联目标 WorkItem

- **动作**：按 Project A 作用域查询/定位目标 WorkItem A1（`71000000-0000-4000-8000-000000000001`），读取其当前 revision（`4d809881…`），并在 Context Graph 中建立或草拟 `WorkItem(A1) --Implements--> GitHubIssue(#142)` 关系（带 `RelationProvenance`）。
- **产品入口接线位置**：
  - **基线 `8518291` 现有入口**：
    - CLI：`apps/mcbtodo/src/vault_cli.rs` (`vault list-work-items --id <UUID>`) 与 `apps/mcbtodo/src/main.rs` (`query --query-json ... --json`)，经 `crates/application/src/work_query.rs` 查询单快照。
    - MCP：`apps/mcbtodo/src/mcp/tools.rs` (`get_work_item`、`query_work_items`)。
    - Daemon IPC：`apps/mcbtodo-daemon/src/server.rs`（`QueryWorkItems` 走 `QueryCache`）。
  - **Phase 7 目标接线**：Context Index / Relation Store（`crates/context` + `crates/storage-sqlite` 可重建索引与受控关系持久化）提供 `Relation { id, source, target, kind: Implements, provenance }`；写关系须经作用域校验（`source.project == target.project == Project A`），且在用户批准前不修改 Vault Markdown。
- **可观察状态**：
  - 项目限定查询仅命中 Project A 的 2 条匹配项（`A1`、`A2`），不含 Project B（`B1`、`B2`）或未归属项（`U1`）。
  - A1 投影字段：`status = todo`、`readiness = ready`、`revision = 4d809881…`；A3 投影字段：`readiness = blocked(prerequisite_ids=[A1])`。
  - Context Graph 关系查询返回 `77000000-0000-4000-8000-000000000001`（或待审 ChangeSet 中待应用条目），Vault tree SHA-256 仍为 `fc7cd3b2…`。

### Step 3：提取指定提交的代码上下文（含 MCP 规范文档与 Context Assembly）

- **动作**：从本地 Git 仓库 `repos/atlas-cache` 提取指定提交 `db50d2f6960b7b49e347876e714a51da5d2aaae2` 的树/文件内容（`src/retry_backoff.rs`、`tests/retry_backoff_test.rs`），从离线 MCP ContextProvider 读取 `mcp://atlas-context/docs/retry-backoff-spec.md`，在 `ContextBudget`（`max_items=8`, `max_bytes=8192`）与 Project A 隔离约束下组装确定性 `ContextSnapshot`。
- **产品入口接线位置**：
  - **基线 `8518291` 现有边界**：本地 `git` 可只读读取仓库对象；`apps/mcbtodo/src/mcp.rs` 当前是本地 MCP 服务端而非外部 MCP ContextProvider 客户端。
  - **Phase 7 目标接线**：`GitContextProvider`（读取本地指定 commit 与受限文件子集）、`McpContextProvider`（离线/受控外部 MCP 资源解析）与 `ContextAssembler`（位于 `crates/context` / `crates/application`，按 `AgentJob.project_scope` 过滤并实施 `ContextBudget`，禁止默认注入全 Vault 或跨项目内容）。
- **可观察状态**：
  - 组装得到的 `ContextSnapshot`（对应样本 `agent/agent-job.json`）包含恰好 5 个 Project A 作用域条目（Project A、WorkItem A1、Issue #142、Git Commit `db50d2f6…` 的 2 个小文件、MCP Atlas Spec），紧凑字节数 `<= 8192 B`（当前样本 2,621 B）。
  - 扫描整个序列化 `ContextSnapshot` 确认 **0 命中** `MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C`、`MCBTODO_SYNTHETIC_EGRESS_CANARY_UNASSIGNED_4D2E8B`、Project B UUID/slug/Issue #88/MCP URI/Git SHA 与 B1/B2/U1 UUID。
  - Vault tree SHA-256 保持 `fc7cd3b2…`（零写入）。

### Step 4：生成实现计划（AgentJob 执行与待审 ChangeSet 生成）

- **动作**：使用授权策略（`agent/agents-policy-authorized.toml`，授予 `capability = "case5_plan_from_context"`、对应固定 `revision`、`max_output_bytes = 4096`）执行有界确定性本地 `AgentJob`（`74000000-0000-4000-8000-000000000001`），生成结构化实现计划与待审 `ChangeSet`（`76000000-0000-4000-8000-000000000001`），停在人工审核边界。
- **产品入口接线位置**：
  - **基线 `8518291` 现有入口**：
    - 授权与预算：`crates/platform/src/agent_policy.rs` (`agents.toml` 解析与校验)、`crates/execution/src/agent.rs` (`execute_request`、`authorize`、`max_output_bytes` 检查)、`apps/mcbtodo-worker`（隔离单次 attempt 执行）、`apps/mcbtodo-daemon/src/runtime.rs`（每 Run 上限 4 次 Agent 调用 / 60s 累计时长、Attempt fence、`outcome_unknown`）。
    - 提案队列：`crates/application/src/proposal.rs` (`ProposalCore`)、`crates/client/src/proposal.rs` (`Queue`)、`apps/mcbtodo/src/proposal_cli.rs` (`proposal list/show/apply/reject`)。
  - **Phase 7 目标接线**：将 `AgentRequest` 升级/扩展为 `AgentJob`（携带 `ContextSnapshot`、`ToolPolicy`、`ExecutionBudget`、`OutputContract`、`ApprovalPolicy`），将 `ProposalCore` 扩展为支持多操作、带 `expected_revisions` 的统一 `ChangeSet`（覆盖 Context Relation + Evidence + WorkItem 状态更新），并经 CLI/TUI 差异预览入口审阅。
- **可观察状态**：
  - 输出紧凑 JSON 字节数 `<= 4096 B`（当前样本 2,377 B），不含任何禁止/外发检测标记。
  - 生成待审 `ChangeSet`（`status = pending`，`approval_required = true`），绑定 A1 的精确 `expected_revision = 4d809881…`。
  - **审批前零写入断言**：完整 Vault 目录树 SHA-256 与 Step 1 前完全一致（`fc7cd3b2…`），仅私有状态目录/队列产生待审记录。

### Step 5：记录 Evidence（产物持久化与来源关联）

- **动作**：将实现计划产物（`artifact_id = 75000000-0000-4000-8000-000000000001`）与执行证据（`run_id = 74000000-0000-4000-8000-000000000001, step_index = 4`）持久化到受控 Artifact/RunStore，并准备将其绑定到 WorkItem A1 的 `evidence` 字段及 `RelationKind::Produces` / `Verifies` 关系，附带来源清单（Issue #142、Commit `db50d2f6…`、MCP Spec）。
- **产品入口接线位置**：
  - **基线 `8518291` 现有入口**：
    - `crates/storage-sqlite/src/run_store.rs`（持久化 Run/Step Trace 与 Artifact 字节）；
    - `apps/mcbtodo/src/workflow_runtime_cli.rs` (`workflow trace` / `workflow artifact`)；
    - `apps/mcbtodo/src/vault_cli.rs` (`vault work-item-evidence --id <UUID>`) 读取 `mcbtodo.work-item/v2` 的 `evidence` 与 `workflow_revision`（参见 `tests/fixtures/work-item-fields/work-items/details.md`）。
  - **Phase 7 目标接线**：统一 Artifact/Evidence 管理接口，支持将 `AgentJob` / `WorkflowRun` 的成功步骤产物原子关联到原生 `mcbtodo.work-item/v2` 的 `evidence`（校验 `trace.status == "succeeded"`，拒绝失败/跳过/缺失/未确认步骤）。
- **可观察状态**：
  - Artifact 内容摘要与 `deterministic-plan-output.json` 计划内容一致，来源引用可追溯至 Issue #142、Commit `db50d2f6…` 与 MCP Spec。
  - 在 Step 6 批准应用后，`mcbtodo vault work-item-evidence --id 71000000-0000-4000-8000-000000000001` 返回该 `evidence` 记录（`run_id = 74000000-0000-4000-8000-000000000001, step_index = 4`）。

### Step 6：批准后更新状态（审阅、Revision 校验写入与写后投影）

- **动作**：人工审阅 `ChangeSet` 差异预览及 `expected_revisions` 后显式批准并应用：在 Vault 写锁下重验 A1 原始 revision (`4d809881…`)，写入 Evidence 与状态转换 `todo -> completed`（以及 Context Graph 关系），并验证写后投影与隔离性。
- **产品入口接线位置**：
  - **基线 `8518291` 现有入口**：
    - 提案审阅/确认：`apps/mcbtodo/src/proposal_cli.rs` (`proposal show` / `proposal apply`) 与 `crates/tui/src/tui/` 审批弹窗；
    - WorkItem 状态写入：`apps/mcbtodo/src/vault_cli.rs` (`vault set-work-item-status --id <A1> --revision <rev> --status completed`) → `crates/application/src/lib.rs` (`VaultCommands::set_work_item_status`) → `crates/vault/src/persistence.rs` (`VaultStore::set_work_item_status`，写锁内重验 revision 与依赖完成状态，原子替换发布)；
    - 批量/审阅提交参考：`crates/application/src/work_item_batch.rs` (`review_work_item_batch` / `commit_work_item_batch`)。
  - **Phase 7 目标接线**：`ProposalCore` / `ChangeSet` 执行器在统一审批后调用受锁 Vault 写入器（更新 A1 的 `status` + `evidence`）并提交 Context Graph 关系，写入失败或冲突时整批 fail-closed 且保留原始字节。
- **可观察状态**：
  - `ChangeSet` 状态变为 `applied`（幂等重放返回既有回执）。
  - A1 文档更新：`status = completed`，产生新 revision（`!= 4d809881…`），保留 UUID、标题、正文、依赖与标签；`vault work-item-evidence --id <A1>` 可读到新 Evidence。
  - 依赖传播：A3 (`71000000-0000-4000-8000-000000000003`) 的 `readiness` 自动从 `blocked` 翻转为 `ready`。
  - 隔离不变式：Project B 文档（`project.md`、`B1`、`B2`）与未归属文档（`U1`）的原始字节 SHA-256 与初始值 100% 相同；`mcbtodo validate` 退出码 `0`。

---

## 3. 负向与不变式断言定义（7 项必测）

| # | 断言类别 | 样本输入 | 预期产品行为与硬断言 |
| --- | --- | --- | --- |
| N1 | **无授权 (`unauthorized`)** | `negative/agents-policy-unauthorized.toml`（无 `[[allow]]` 条目）或缺失 `agents.toml` / 不匹配 `(capability, revision)` | Worker/宿主在派发前 fail-closed 拒绝（`AgentError::Unavailable` / `AgentError::Rejected`）；Agent 适配器收到 **0** 次连接/请求；Vault 写入 **0** 字节。 |
| N2 | **错误项目 (`wrong-project`)** | `negative/wrong-project-request.json`（尝试把 Project B 的 Issue #88、WorkItem B1、MCP Boreal 资源或 Boreal commit 绑定到 Project A 的 AgentJob） | 上下文解析、关系绑定与 AgentJob 作用域校验返回 `project_scope_violation`；Agent 输入中 **0** 条 Project B 实体、**0** 处 canary；Vault 写入 **0** 字节。 |
| N3 | **局部输入缺失 (`partial-missing-input`)** | `negative/partial-missing-input.json`（Issue #999 → 404 stub；不存在的 Git commit `deadbeef…` → `git` exit 128；MCP 缺失资源 → JSON-RPC `-32002`） | Fail-closed 并返回明确缺失来源诊断（指明 provider 与 `EntityRef`）；禁止静默伪造占位上下文或跳过校验写入 Vault；Vault 写入 **0** 字节。 |
| N4 | **预算超限 (`budget-exceeded`)** | `negative/over-budget-output.json`（上下文请求 12,288 B > `max_bytes` 8,192 B；Agent 输出 4,508 B > `max_output_bytes` 4,096 B；及每 Run 4 次调用 / 60s 上限） | Context Assembly 严格受 `max_items`/`max_bytes` 约束（拒绝或按同项目有界裁剪，不得溢入跨项目数据）；超限 Agent 输出按既有契约被拒绝或封锁为 `outcome_unknown`（不提交步骤、不退回预算、不自动重放、Vault 写入 **0** 字节）。 |
| N5 | **Stale revision (`stale-revision`)** | `negative/stale-revision-changeset.json`（使用过期 revision `0000…0001`，或在审批前外部改写 A1 使其真实 revision 漂移） | Vault 在写锁内比对原始字节 SHA-256 失败并返回 `StaleRevision` 冲突（CLI 退出码非 0）；Vault 完整目录树 SHA-256 与尝试前 100% 相同（零部分写入）；刷新重读后方可重新审阅提交。 |
| N6 | **审批前零写入 (`zero-writes-before-approval`)** | Steps 1–4 完整只读读取、上下文组装与 `AgentJob` 生成待审 `ChangeSet` | 在显式批准前，Vault 目录（忽略瞬态 `.mcbtodo-vault.lock`）的规范树 SHA-256 必须与初始值 `fc7cd3b2d48c3aed75e336f59544418ff0eaa0316c9b37be95e0ec430643fa4f` **逐字节一致**；待审队列仅存在于独立隔离状态目录。 |
| N7 | **无关内容不进入 Agent 输入 (`unrelated-content-excluded`)** | `agent/agent-job.json` 及运行时拦截的真实 Agent 请求体 | 序列化后的 `ContextSnapshot` 与 Agent 实际收到的外发请求字节流必须 **0 命中** `manifest.json` 中全部 11 个禁止子串（含 `MCBTODO_SYNTHETIC_EGRESS_CANARY_BOREAL_7F3A9C`、`MCBTODO_SYNTHETIC_EGRESS_CANARY_UNASSIGNED_4D2E8B`、Project B UUID/名称/slug/Issue #88/MCP URI/Git SHA、B1/B2/U1 UUID）。校验器另带正向自检：向输入注入任一 canary 必须被检测器捕获失败。 |

---

## 4. 门禁分层：当前实测样本门禁 vs. Phase 7 产品路径重放

| 检查项 | 分类 | 说明与归属 |
| --- | --- | --- |
| 两次独立临时目录重建确定性对比（含真实本地 Git commit/tree/blob 与全量文件树 SHA-256） | **当前实测样本门禁**（基线 `8518291` 已实测通过） | 由 `verify.mjs` 离线执行，证明样本包 100% 确定性可复现。 |
| 稳定标识（UUID / EntityRef / Git SHA / Canary）与全部 28 个物化文件原始字节 SHA-256 核对 | **当前实测样本门禁**（基线 `8518291` 已实测通过） | 防止样本漂移或静默篡改。 |
| 跨工件引用一致性（Vault 依赖与项目归属、Issue #142 → Commit `db50d2f6…` → A1、ContextSnapshot / ChangeSet 精确 revision、预算边界与 canary 检测器正向自检） | **当前实测样本门禁**（基线 `8518291` 已实测通过） | 锁定样本契约与检测器有效性。 |
| 基线产品实测：`mcbtodo validate`、`vault list-work-items --all-schemas`、共享关键词 `retry-backoff` 未限定查询（命中 5 项）vs. Project A 限定查询（仅命中 A1/A2）、`mcp serve` 只读调用与 Vault 树零写入不变式 | **当前实测样本门禁**（基线 `8518291` 已实测通过） | 实测验证当前 `8518291` 产品读路径、关键词碰撞陷阱与只读零写入。 |
| 基线产品实测：临时副本上 `vault set-work-item-status` 过期 revision 拒绝（exit 1 + 零写入）与正确 revision 完成 A1（A3 `blocked -> ready`，Project B 与 U1 原字节不变） | **当前实测样本门禁**（基线 `8518291` 已实测通过） | 实测验证基线乐观并发控制与写后依赖传播。 |
| `ContextGraph` (`EntityRef` / `Relation` / `ContextIndex`) 持久化与查询 | **须用 Phase 7 产品路径重放** | 随 Phase 7 正式实现（由 `task_a2670d21ce63` 等从 Phase 6 后继接入）重放本样本。 |
| `GitHubContextProvider` / `GitContextProvider` / `McpContextProvider` 离线传输适配与局部输入缺失 fail-closed（N3） | **须用 Phase 7 产品路径重放** | 用本样本 `providers/` 与 `repos/` 接入真实 Provider 实现，不访问真实网络。 |
| `ContextAssembler` 在产品代码内强制 Project A 隔离、预算限制（N2/N4/N7）与真实外发抓包零 canary 验证 | **须用 Phase 7 产品路径重放** | 用隔离本地 mock Agent 捕获真实请求字节并扫描全部 11 个禁止子串。 |
| `AgentJob` 经 Worker + `agents.toml` 授权拒绝（N1）+ `max_output_bytes`/时长/次数预算执行（N4） | **须用 Phase 7 产品路径重放** | 复用既有 Worker/Daemon 边界，端到端执行授权/未授权/超限样本。 |
| 统一多操作 `ChangeSet`（Relation + Evidence + WorkItem 状态）审批前零写入（N6）、过期 revision 拒绝（N5）与批准后原子/可恢复应用（Step 5–6） | **须用 Phase 7 产品路径重放** | 在 CLI/TUI 审批路径完整重放，断言写前写后 Vault 树、Evidence、A3 就绪翻转与 Project B 字节不变。 |
