<a name="recoverable-task-creation"></a>
# 创建任务时服务中断，如何确认只写了一次

[示例工作流](graph.yaml)先保存第一份报告，再用 `task.create@2` 创建任务。如果服务在任务写入和回执保存之间退出，重启后必须先核对 Rust OS 项目里的任务。只有能确认结果，工作流才能继续生成最后一份报告。

<a name="process-crash-and-restore-smoke"></a>
## 复现中断和恢复

在 Linux 完整 Git 检出的根目录运行，需要 [Rust stable 和构建工具](../../../CONTRIBUTING.md#在本地运行)。[工程驱动](../../../xtask/src/engineering.rs)在单独的 `effect-crash` 目录构建能在指定位置中断的核心。不要传入普通发行程序，也不要把测试程序装成日常服务。

```sh
env -u MCB_SESSION TMPDIR=/tmp cargo xtask smoke-effect-receipts
```

[测试](../../../xtask/src/smoke/effect_receipts.rs)为每种情况建立临时 HOME 和 [Markdown 样本库](../vault/)副本。它主动中止服务，备份停机现场，另找一个新目录恢复，再核对两边的任务、前后步骤与回执。六种情况都应输出 `exactly one Task and one receipt`，再次重启也不重复创建。

| 中断位置 | 中断时库内的文件 | 恢复后的回执 |
| --- | --- | --- |
| 提交意图前 | 无暂存文件，无任务 | `published` |
| 提交意图后 | 无暂存文件，无任务 | `published` |
| 任务可见前 | 仅有暂存文件 | `published` |
| 任务可见后 | 任务已在目标路径 | `reconciled` |
| 提交回执前 | 任务已在目标路径 | `reconciled` |
| 提交回执后 | 任务已在目标路径 | 复用原来的 `published` 回执 |

另外五种冲突应输出 `outcome_unknown`。测试会分别修改、移动或删除任务，修改目标项目，或保留暂存文件并把相同内容复制到目标路径。重启与恢复都必须保留人的修改和原有步骤，不能自动补写。若没到中断点，先核对构建日志中的 `mcbtodo/effect-crash-test` 特性和所用程序，再用上面的命令重建。

## 怎样读回执

本例的运行编号是 `40000000-0000-4000-8000-000000000038`。步骤从 0 开始计数，索引为 1 的 `create` 的 EffectId 与任务 UUID 都是 `95a5715e-51ee-5f81-a29d-38e7182e95da`。这些编号只属于临时库，测试结束时会清理现场。

若另行运行这张图并保留了记录，可用 `mcbtodo workflow artifact <运行编号> 1` 查看任务创建的 JSON 回执。`observation` 为 `published` 表示本次发布任务，为 `reconciled` 表示核实了先前已发布的任务。遇到未知结果，用 `mcbtodo workflow inspect <运行编号>` 核对 EffectId 和原因，按[处置说明](../../../docs/workflows.md)检查原始记录。确认前不要重新运行。

这里验证服务内的本地任务创建。脚本与 Worker 的执行环境另见[离线研究工作流](../workflow-case4/README.md)，审核中断见[历史运行](../workflow-history/README.md)。
