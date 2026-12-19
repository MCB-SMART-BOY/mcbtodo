# 备份、迁移和恢复 Vault

本页的备份、恢复和迁移命令仅适用于 [Markdown 工作区](vault-markdown.md)。创建新根请看[单根 SQLite 指南](workspace-root.md)。已有 Markdown 库转入根 Scope 的方案见[工程架构](vault-architecture.md)。以下演练只检查 Markdown 文件间的转换，不能用来备份 SQLite 根或切换到新根。

| 目标 | 使用什么 | 能恢复什么 |
| --- | --- | --- |
| 换机器、升级前留退路 | `backup`、`backup --verify` 和 `restore` | 默认工作区、日计划与撤回依据、视图、偏好、历史和工作流。设备授权单独处理 |
| 将一批 Task、WorkUnit 转成原生 WorkItem | 审阅迁移计划，再按 UUID 应用 | 事务保留原始字节。回退要先检查当前内容和引用 |
| 交给图工具分析或在两库之间转移工作 | [导出与交换](exchange.md) | 只包含所选格式明确支持的数据 |

## 先做一次可恢复的备份

**先看 `mcb backup --help` 是否有 `--verify`。** 以下为 Unix 开发版流程。已发布的 [0.2.3](release-0.2.md) 生成 `mcbtodo-backup-v1.json`，缺少日计划、单项撤回、键位、保存的视图和 Codex 设置。当前[恢复入口](../apps/mcbtodo/src/backup.rs)要求备份目录只含这一种清单或开发版的 `mcbtodo-backup-v2.json`，还要通过内容和业务校验。原机还在时，保留旧版备份及原始私有目录，在原路径换用新版工具重新备份。仅有旧备份时，缺失的历史无法重建。

先处理[未完成的发布](recovery-daily.md)，退出客户端，停止前台 Daemon 或运行 `systemctl --user stop mcbtodo-daemon.service`。暂停同步软件和外部编辑。选择私有、空间充足的位置。备份、核验、恢复和恢复自动化都不接受 `--vault` 或 `--timezone`。示例中 `trial` 下的目录用于演练，请把正式备份另存到可信介质。

```sh
umask 077
trial=$(mktemp -d "$HOME/mcb-check.XXXXXXXX")
mcb backup "$trial/backup"
mcb backup --verify "$trial/backup"
mcb restore "$trial/backup" "$trial/restored"
HOME="$trial/restored" mcb validate
HOME="$trial/restored" mcb doctor
```

`--verify` 在系统临时目录执行完整恢复后清理，需要能容纳一份工作区。它检查文件清单、内容和导入流程，无法验证备份来源、桌面环境或远端服务。请保护整个备份目录，里面有原文、历史、脚本和配置，未加密。跨机复制后再核验一次。切勿把备份的 `data/` 当作 HOME 直接启动。

`restore` 第二个参数是新 HOME 的**最终路径**，父目录须存在，目标须为空或尚未创建。用该 HOME 启动同一构建的程序。日计划和撤回记录会绑定这里的库路径，事后另移目录需重新从备份恢复。现有非空用户目录不能原地合并。Linux 上请选短路径，路径过长会导致 Daemon 无法创建 Unix socket。正式启动还应检查 [已发布的 Workflow 快照如何校验](storage-and-sync.md#published-workflow-compatibility)。

### 恢复后核对什么

1. 查看 [迁移范围](storage-and-sync.md#工作区备份的范围)。`doctor` 应提示自动化暂停。Linux 上在独立终端用恢复后的 HOME 启动新版 `mcbtodo-daemon`，其他终端也使用同一 HOME。检查 `mcb today`、`mcb plan list`、`mcb workflow runs` 和 `mcb workflow revisions`。日常操作可用，重新查看计划才能获取新的确认凭据。
2. 核实旧机器已停止执行。按已知调度 ID 用 `mcb workflow schedule inspect ID` 核对错过的运行和触发条件。需要时停用规则、取消排队的运行，查清结果未知的外部操作。启动自动化后，积压的事件和到期工作可能立即执行。检查 `worker_slots`、时区和端点。需要脚本时按[工作流说明](workflows.md)逐项重新授权。按[提供方设置](agent-adapter.md)审阅旧配置后再配置本机。
3. 确认接管时，停止恢复副本的 Daemon，在该 HOME 内运行 `mcb resume-automation --confirm`，再启动服务。做演练可以一直保持暂停。旧版 Daemon 不识别暂停标记，请勿用它启动恢复后的目录。

### 中断和失败

备份与恢复先在目标同级的私有临时目录写入并同步，再发布整个目录。中断后目标仍空或不存在时可重试。目标已有内容时先核验或检查该副本，保留源目录和原包。强制终止可能留下 `.mcbtodo-backup-*`、`.mcbtodo-restore-*` 或临时区的 `.mcbtodo-verify-*`。只有确认对应进程已退出、正式副本可用后再清理遗留目录。请勿把残留文件混入新工作区。

未决日计划、库身份初始化前残留的旧作用域、损坏的工作流产物或缺失的待执行版本都会阻止备份。先保留原库和私有状态，核对归属与缺失文件。不要通过删除历史、修改清单来强行过检。若要退回旧程序，请还原升级前的独立副本。

## 判断能否迁移

旧 Markdown 库可以同时包含 Task、WorkUnit 和原生 WorkItem。从仓库根目录复制[固定回归输入](../tests/fixtures/vault/)到临时目录后演练。检查自己的数据时，把 `vault` 设为上面的恢复副本，并使用实际时区。报告可能含完整正文和事件，按原库权限保管。

```sh
scratch=$(mktemp -d)
vault="$scratch/vault"
cp -R tests/fixtures/vault "$vault"
mcb --vault "$vault" --timezone Asia/Shanghai vault coverage --json
mcb --vault "$vault" --timezone Asia/Shanghai vault work-item migration-preview --json
mcb --vault "$vault" --timezone Asia/Shanghai vault work-item migration-rehearsal --json
```

| 命令 | 看哪里 | 何时停下 |
| --- | --- | --- |
| `coverage` | 根身份、业务路径、忽略项、未支持项和错误 | 不通过时输出报告并返回 1。先查错位文档、链接和根声明 |
| `migration-preview` | 逐项映射、`blocked`、`workspace_checks_required` | 生成报告即可返回 0，仍须逐项排除阻塞 |
| `migration-rehearsal` | 临时副本切换、重读、回退结果 `switched` 和 `rolled_back` | 阻塞时返回 1。未核对的设备状态仍须检查，可配合同次备份的 `--workspace-snapshot` |

演练验证一次全库转换，不会切换原库或重放工作流。具体映射、周期模板和历史事件见 [Markdown 转换演练](vault-markdown.md)。

## 按 UUID 迁移选中的文档

先在恢复副本走完一轮。正式切换时，在真正的目标库上**重新生成并审阅**计划。选定同一 Vault、同一时区，计划放在库外。下面继续用 `trial` 下的副本。

```sh
vault="$trial/restored/.mcbtodo/vault"
mcb --vault "$vault" --timezone Asia/Shanghai vault work-item reviewed-migration-preview --json > "$trial/reviewed.json"
```

按 UUID 核对源路径、修订、正文、目标字段和引用。`previewable` 只说明单项可预览。即使有 `blocked`，生成报告也可以返回 0。此处生成的 `reviewed.json` 才能交给 `migration-apply`。把占位符替换为审核过的编号，多项就重复传入 `--id`。

```sh
mcb --vault "$vault" --timezone Asia/Shanghai vault work-item migration-apply \
  --plan "$trial/reviewed.json" --id WORK_ITEM_UUID
mcb --vault "$vault" --timezone Asia/Shanghai validate
```

写入前会在锁内重新核对。保存返回的事务 UUID 和库内 `.mcbtodo-work-item-migrations/`。发现版本变化时重新审阅，勿手改计划绕过校验。

## 中断后选择一个方向

保持停写，先保留现场。以下两条命令**二选一**。第一条续跑，第二条请求回到原文。已编辑目标或回退后引用无效时需要人工核对。

```sh
mcb --vault "$vault" --timezone Asia/Shanghai vault work-item migration-recover --transaction TRANSACTION_UUID
```

```sh
mcb --vault "$vault" --timezone Asia/Shanghai vault work-item migration-recover --transaction TRANSACTION_UUID --rollback
```

恢复后重新运行 `validate` 和 `vault coverage --json`。核对完成再启动服务和外部同步。其他中断请按写入来源分流。

- [日常完成与撤回](recovery-daily.md)按业务回执核对。
- [`vault apply-plan`](vault-plans.md) 未完成时使用 `vault recover-plan`。
- [存储与同步](storage-and-sync.md#explicit-workitem-migration)记录正式迁移的批次约束与历史检查。

[返回文档目录](README.md)
