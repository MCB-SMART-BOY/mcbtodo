# §18 Case 4 离线研究工作流验收

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase5-case4-fixture)。当前复测见[工程手册](../../docs/engineering.md)。

2026 年 11 月 29 日在 Linux AArch64 执行。固定 Runtime 基线
`8518291289b79f4d3c6bf3c532b9f57cc331598a`。干净候选
`f4cf3e061f7c7dd43e3e8b09a82bdf9efaefe21a`。基线构建和候选构建前的
`git status --porcelain` 均为空。三个候选应用二进制与基线二进制哈希相同。
候选变更限于测试样本、复跑器和文档。

## 实际执行

1. CLI 发布有效、旧审阅和校验失败三份 revision。复跑器从发布库读取原始字节，
   校验 SHA-256，删除临时草稿及脚本，再启动独立 Daemon。
2. CLI 入队指定 Run ID 和 `2026-01-01T00:00:00Z`。
   真实 Worker 通过 Bubblewrap 执行 `read`、`experiment`、`validate`。
   读到固定配置后生成 `[1,4,9,16]`，校验通过，报告保留样本数 4 及总和 30。
   失败路径生成 `[1,4,9]` 和总和 14 的诊断，跳过正常报告、Agent、审批和 Task。
   该 Run 正常结束，`validate` 的业务结果为 `valid: false`。
3. `report.create@1` 写入 History 报告，`workflow artifact` 读回精确字节。
   Agent 由真实 Worker 经 Unix socket 请求报告文本，使用固定的离线答复。
   `workflow inspect` 返回含标题和目标 Project 的待审信息。
4. CLI 拒绝旧 revision 的等待运行。将它的审阅凭据提交给新 revision 的待审运行
   返回退出码 1，复用 Run ID 请求不同 revision 同样返回 1。在这些观测点以及
   重启恢复后的待审点，Vault Markdown 逐字节相同，Task 目录无暂存稿。
   基线的过期检查发生在审阅凭据及 revision 绑定处，没有依赖墙上时间超期。
5. 第一次强制停 Daemon 后，前七条 History 记录和待审凭据原样恢复。
   以当前凭据调用 `workflow approve`，`task.create@2` 发布一份 Task，
   关联一个 EffectReceipt。第二次重启后，用完全相同的参数两次入队均返回
   已完成的 Run。重复审批被拒，Task 字节及原始回执保持一致。
6. 保守恢复由 `smoke-effect-receipts` 的发布故障矩阵取证。
   无法证实副作用的冲突保留 `outcome_unknown`，同 Run ID 重投不执行，
   恢复及还原继续保持该状态。`smoke --sandbox` 另覆盖 Worker 失联的保守分支。

所有七个业务步骤都通过真实基线入口，人工决定由复跑器显式调用 CLI。
Workflow v2 和新版 Agent 集成的独立接线与复跑要求见
[联合 SHA 接线](../../tests/fixtures/workflow-case4/README.md#联合-sha-接线)。

## 固定身份与原产物

| 观察项 | 记录 |
| --- | --- |
| 有效 revision | `484e4eb147d6550fb6fc1c4f97ebbe06faf5a90c04af2ec7300d58cbf8c8a276` |
| 旧审阅 revision | `31d79c64c524ec7d564d5657108a018aa613e0af45ff9914837e851c1ca95072` |
| 校验失败 revision | `85d30280e68432374c2e296218f08109af3b7b13469569b134b2a3735446fdc3` |
| 有效 Run 和报告位置 | `b5634021-da4d-8a64-b2c4-d03e8c317573`，step `5` |
| 原报告 SHA-256 | `e27225e5b3bbb1c6fff0a44983a7308e2742dbe2c2050ad2a42c14f284005eab` |
| 回执位置及 Task UUID | 同一 Run 的 step `8`，`fa4b857d-1cec-5a4d-965a-65a23e0bb013` |
| Task 原文 SHA-256 | `47b0282c4920fa69185b3a92bc0b788639005181d8891344597dac1190b88c0e` |
| 四份 manifest 的 SHA-256 | `54bcfa71846e63c540bcaa7f23426d6b1784466fa0331e84290f95712e5fcf0b` |

基线应用和干净候选应用各从两份独立临时 HOME 重建，共四份 manifest。
实例键由固定输入重建。物理 Attempt UUID 和记录时间留在原始回执，
其原始哈希会随新建运行变化。同一运行跨重启读取的原始回执逐字节相同。
脚本日志里的 stdout/stderr 经 `workflow artifact` 原样读取。公开结果
不单独暴露成功子进程的退出码，执行成功以 Worker 返回的 `succeeded`
和结构化结果取证。CLI 原始返回码和 Daemon 终止信号在 `processes.ndjson`。
Daemon 的成功复跑日志有对应的 stdout/stderr 文件。

## 复跑记录

`commands.tsv` 和 `exits.tsv` 记录候选检查的实参和退出码。基线先在干净
`8518291289b79f4d3c6bf3c532b9f57cc331598a` 执行下列应用构建，之后用该
批二进制运行候选新增复跑器。

```sh
export CARGO_BUILD_JOBS=6 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
export CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=true
unset DBUS_SESSION_BUS_ADDRESS MCBTODO_TEST_EFFECT_CRASH
ulimit -c 0
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker \
  --features mcbtodo-daemon/effect-crash-test
```

`cargo xtask check`、示例 Vault 校验、History、Action Registry、Case 4
和全量 sandbox smoke 均返回 0。第一次 EffectReceipt smoke 复用了
workspace check 后的 `target/debug`，在等待 `before-intent` 故障点时
超时。用独立 target 目录重建带 `effect-crash-test` 的应用后，11 个
故障场景全部通过。证据保留两次退出码和日志。

`baseline/` 与 `candidate/` 各含两次重建的证据。`processes.ndjson`
保留真实 CLI 输出和关键写入观测，`manifest.json` 保存可重建的 History
和实例键。候选目录附原始发布快照、脚本日志、报告、离线 Agent 请求及答复、
Task、回执和重新读取的回执。`files.sha256` 固定已保存的原始证据，
`rebuild-output.sha256` 记录复跑器输出全量哈希。
