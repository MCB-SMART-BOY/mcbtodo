# Phase 5 joint-candidate acceptance checklist (#64)

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-node-acceptance)。当前复测见[工程手册](../../docs/engineering.md)。

Use one clean joint commit for the formal v2 runtime, registered Actions and the #63 Case 4 handoff. Record product commit, OS and tool versions, fixture and binary digests, raw commands with exit codes, per-node trace and artifacts, state transitions, Vault hashes, and final Git status. Use the same offline disposable homes, sandbox and approval settings as the baseline runner. The candidate plan below is pending until a joint product commit provides the corresponding entry points.

## 1. Replay the v1 goldens and #61 API evidence

- [ ] Run the regression suite from the clean joint commit. It runs the measurement, v1 history, Action Registry, Effect Receipts, sandbox and #61 APIs through the retained product routes. Baseline-specific rejection probes are skipped because the candidate should have working v2 wiring. Use a new output path on each run.

```sh
uv run --offline --no-project --no-env-file evidence/phase5-node-acceptance/run.py \
  --regression-only --out target/phase5-joint-regression
```

- [ ] Repeat the history smoke with `--baseline-bin-dir /absolute/path/to/a429008/target/debug` on that runner command to test old-binary → candidate restart. Build that input locally at `a429008d03c11e425aaf3b9b6039a5a93baa5244` with `CARGO_NET_OFFLINE=true cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker`. Compare the revision and original bytes, waiting state and approval, committed prefix and complete traces, artifact, completion/Evidence and proposal through restore. Run the legacy graph directly or demonstrate an explicit migration that preserves UUIDs, references and evidence. [Golden history](../../tests/fixtures/workflow-history/README.md)
- [ ] Assert the Registry revision and golden extension trace, exact artifacts, duplicate-run no-op and tampered-manifest rejection. Keep the six Effect Receipt crash windows and five conflict variants, plus the real Script interruption checks. Preserve existing fail-closed and sandbox behavior. [Registry golden](../../tests/fixtures/workflow-action-registry/README.md) · [Receipt fixture](../../tests/fixtures/workflow-effect-receipts/README.md)

## 2. Run the v2 product path and independent control cases

- [ ] **Publish.** Start with a versioned graph containing one real typed `work.query` and a typed consumer. Pin the fixture, `as_of=2026-11-24T15:30:00Z`, `Asia/Shanghai`, the #61 Alpha Project and query limits. Run product CLI `workflow validate <draft>` and `workflow publish <draft>` using the candidate's documented syntax. Capture the revision and published graph/IR with locked descriptor and schema digests. Republish and compare revision bytes. Use wrong list element type, unknown Record schema/version, missing required field, unauthorized capability and a changed manifest binding for negative runs. Assert nonzero exit and unchanged revision/queue/bytes at the relevant boundary.
- [ ] **Execute from publication.** Remove the draft, start the built Daemon in the disposable home, then use the documented equivalent of `mcbtodo workflow run <revision> --run-id <fixed-uuid>` and `workflow inspect`, `workflow trace`, `workflow artifact`. Capture the final state and real `NodeInstance`/Attempt evidence. Compare the emitted `QueryPage@1` with the #61 full, partial and empty digests, including ordering, source revisions, date vs zoned instant and narrow scope. Bind the Record and its `List<Record<WorkItemRow@1>>` into a runnable consumer. Compare canonical bytes across the producer and consumer boundaries, distinguish `[]`, `Option::None` and invalid missing required fields, and assert unchanged Vault bytes for the read graph. [#61 query inputs and expected outputs](../phase5-workflow-typed-query/report.md)

Run the following independently of the publication and basic query checks. Each scenario needs its own fixture, public invocation, terminal output and state assertions. The listed control names describe the required behavior. Use the candidate's supported spellings and exact versions in the recorded commands.

| Case | Fixture and steps | Assert |
| --- | --- | --- |
| [ ] If / Switch | Use actual queried readiness in a typed predicate and two distinguishable paths. Exercise true, false and any documented default independently. | Only the selected path executes. Skipped paths produce no artifact or write. v1 `condition` remains covered separately. |
| [ ] Map / bounded ForEach | Use #61 `rows` in a graph to classify into `List<Record<Assessment@1>>`. Publish fixtures for empty, one, full page and one above the configured iteration cap. Vary iteration completion order where supported. | Stable instance IDs and exact cardinalities, zero iterations when empty, blocked vs ready assessments, deterministic output order, and a budget rejection before excess side effects. Include restart after a committed iteration and assert no duplicate work. |
| [ ] Parallel branches + Join | Start two independent, authorized script invocations with bounded runtimes and disjoint outputs. Arrange different finish orders on two runs and capture durable start/finish timestamps or Worker observations. Include one required-branch failure. | Both starts precede either finish, proving overlap. Join waits for both terminal parents under its selected policy, runs once, and returns deterministic output. The failed-required-branch case follows the declared policy. |
| [ ] Merge | Exercise a selected-input merge with surviving alternatives in two runs using different branches. | Only eligible input arrives, and output type, conflict rule and order match the published contract. Record whether the product represents this behavior as a Join mode or a distinct kind. |
| [ ] Wait restart | Persist a time-based Wait with a future deadline, stop and restart the Daemon before it, inspect the same Wait, then cross the deadline. Repeat for event waits if supported, including duplicate delivery and a wrong correlation key. | Stable Wait/instance identity, no early successor, one wake and one successor, same terminal history on another restart and resubmission. |
| [ ] Approval restart | Pause before the first write, stop/restart, and inspect pending approval. Exercise rejection and approval in distinct runs, including a stale or duplicate decision. | Durable identity and exact revision/instance/input-bound review, rejection without a write, one authorized write after approval, stale/duplicate decisions leave state and Vault unchanged. |
| [ ] Attempt restart and Retry / Catch | Use the candidate's fault checkpoints with a real executor. Interrupt at a documented safe retry boundary and immediately after a committed result. Use a deterministic transient failure then success, and a persistent failure with a bounded attempt policy and a Catch or failure edge. | Stable instance identity and persisted Attempt ordinals, only a policy-allowed retry, no replay after result commit, capped attempts, exact handled-error payload and exactly one matching successor. Record retry scheduling and skipped success paths when exhausted. |
| [ ] Unknown effect stops | Use an authorized sandboxed process or workspace writer. Observe one output marker or real synthetic change, kill the disposable Worker or Daemon before outcome commit, restart, and resubmit the same run. Set a retry budget greater than zero. Repeat with a receipt-reconcilable write if supported. | Unknown result is durable `outcome_unknown` with no new Attempt, marker, write or successor. Receipt reconciliation is limited to the registered identity/effect and preserves conflicting manual changes. |
| [ ] CallWorkflow / Return | Publish and pin a child revision accepting a typed Record and returning a List. Publish the parent, separately publish a newer child, run the pinned parent, and restart between child result and parent commit. | Locked child revision, propagated typed input and output digests, parent/child instance evidence, and one parent continuation. Reject unbounded recursion. |
| [ ] EmitEvent | Run only when an in-product event entry is available. Emit a fixed event into a disposable journal and replay the same run ID after restart. | One durable event and correlation identity with no duplicate delivery side effect. Track a blocked event integration separately if its product path is still pending. |

## 3. Count around 15–20 distinct usable product node types

- [ ] Begin with the **7** distinct baseline types. Keep multiple versions and Script runner variants as separate evidence rows but count each distinct node type once.
- [ ] Eleven additional types in the table would give an **18-type** candidate inventory. Names for unshipped entries are roadmap labels. The candidate may substitute other real, useful node types with equivalent evidence. Any required Phase 5 control gate stays mandatory regardless of the count.

| Planned product node | Representative success and negative evidence to collect |
| --- | --- |
| `work.query` | Run the product path in section 2 and bind the #61 typed page. Include denied capability and replay-fingerprint mismatch. |
| `work.create` | Create one native WorkItem in a synthetic Project. Assert exact UUID, hierarchy and initial revision, with same-run replay producing no duplicate. Reject a foreign parent. |
| `work.update` | Change a selected field on a pinned WorkItem revision. Assert the new bytes/next revision and reject a stale revision without writes. |
| `work.complete` | Complete a ready synthetic item and preserve run/instance Evidence. Assert one lifecycle event. Reject blocked or already-incompatible state without writes. |
| `calendar.query` | Read a bounded window with synthetic timed and all-day events. Assert effective zone, order and edges, and unchanged source files. Reject invalid bounds. |
| `calendar.find_slot` | Read synthetic availability with one conflict and one valid gap. Assert the exact first slot and empty results for a fully occupied window. |
| `artifact.create` | Persist bytes from a real preceding node in the actual artifact store. Assert digest, media type and size, and verify replay and over-budget behavior. |
| `artifact.read` | Read the stored reference through a typed graph port and compare bytes/digest. Reject missing or mismatched reference without exposing host paths or unrelated bytes. |
| ForEach | Pass the bounded collection scenario in section 2. |
| Join | Pass the overlap, Join ordering and declared failure policy scenario in section 2. |
| Wait | Pass the durable pause/resume scenario in section 2. |

- [ ] For each counted type attach the actual ID, version, graph generation, user-facing command, graph node ID and run/instance identity, output and terminal state, side-effect diff and failure-path evidence. A successful compile or registration, a disabled runner, an API-only adapter, shorthand for another counted type and a mock-only provider are excluded. Keep externally dependent entries pending until their actual product executor can be checked through an authorized offline scenario. Approval can only contribute one type across generations.

## 4. Consume #63 Case 4 output

- [ ] Take the synthetic experiment and report boundary from #63 once delivered. Record its exact revision, fixture and artifact schema/version plus digests and expected exit/output. Bind those outputs to the candidate graph.
- [ ] Publish and run config → sandboxed experiment → validation → report → Agent analysis → approval → follow-up task through product entry points. Assert that bad experiment data emits a diagnostic and cannot reach the protected write. On success verify the report bytes/digest, bound analysis inputs, approval review and exactly one approved follow-up Task with Evidence pointing back to the run and artifact. Verify decline, restart at approval and uncertain execution against the same handoff. Record provider mock evidence separately until an approved real product provider is available offline.
- [ ] Archive the case logs and check artifact hashes and exits against the candidate node matrix. Run `git diff --check`, `git status --porcelain=v1 --untracked-files=all` and `git status --porcelain=v1 --ignored -- examples/vault tests/fixtures`. Keep tracked fixtures and the example Vault clean.
