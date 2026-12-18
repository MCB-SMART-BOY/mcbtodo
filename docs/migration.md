# 备份、迁移和恢复 Vault

先选目标。下面三种操作保存的信息不同。

| 目标 | 使用什么 | 能恢复什么 |
| --- | --- | --- |
| 换机器、升级前留退路 | `backup` 和 `restore` | 默认库、主配置与已有的 `agents.toml`、完成日志、专注与工作流数据库、已发布版本和默认库提案 |
| 将一批 Task、WorkUnit 转成原生 WorkItem | 审阅迁移计划，再按 UUID 应用 | 事务保留原始字节。回退要先检查当前内容和引用 |
| 交给图工具分析或在两库之间转移工作 | [导出与交换](exchange.md) | 只包含所选格式明确支持的数据 |

## 先做一次可恢复的备份

**先核对遗漏项。** `day-plans/` 和 `daily-undo/` 不随内置备份转移。先处理未完成的发布，另存需要的记录。`codex.toml`、`keymap.toml` 与 `saved-views.toml` 也需另行保管。换机后重新核对本地路径、设备身份和授权。详见[实际复制范围](storage-and-sync.md)。

停止前台 Daemon 或运行 `systemctl --user stop mcbtodo-daemon.service`。暂停同步软件及编辑器的自动写入。选择有足够空间、只有自己能访问的位置。下面的两个目标都是新目录，试恢复不会覆盖原工作区。

```sh
umask 077
trial=$(mktemp -d "$HOME/mcb-check.XXXXXXXX")
mcb backup "$trial/backup"
mcb restore "$trial/backup" "$trial/restored"
mcb --vault "$trial/restored/.mcbtodo/vault" validate
```

核对恢复副本中的工作、历史和配置。把备份另存到可靠的位置。发布过工作流时，同时检查[快照兼容范围](storage-and-sync.md#published-workflow-compatibility)。

默认库通过规范路径识别。`~/.mcbtodo/vault` 本身可以指向实际目录，备份会带上该库的提案，恢复时创建真实目录。库内的符号链接会被拒绝。单独指定的外部库要自行备份。

## 判断能否迁移

Task、WorkUnit 和原生 WorkItem 目前可共存。只想运行示例时可以直接在仓库根目录执行以下检查。检查自己的数据时，把 `vault` 设为上面的恢复副本，并使用实际时区。报告可能含完整正文和事件，按原库权限保管。

```sh
vault=examples/vault
mcb --vault "$vault" --timezone Asia/Shanghai vault coverage --json
mcb --vault "$vault" --timezone Asia/Shanghai vault work-item migration-preview --json
mcb --vault "$vault" --timezone Asia/Shanghai vault work-item migration-rehearsal --json
```

| 命令 | 看哪里 | 何时停下 |
| --- | --- | --- |
| `coverage` | 根身份、业务路径、忽略项、未支持项和错误 | 不通过时输出报告并返回 1。先查错位文档、链接和根声明 |
| `migration-preview` | 逐项映射、`blocked`、`workspace_checks_required` | 生成报告即可返回 0，仍须逐项排除阻塞 |
| `migration-rehearsal` | 临时副本切换、重读、回退结果 `switched` 和 `rolled_back` | 阻塞时返回 1。未核对的设备状态仍须检查，可配合同次备份的 `--workspace-snapshot` |

演练验证一次全库转换，不会切换原库或重放工作流。具体映射、周期模板和历史事件见 [Vault 标准设计](vault-standard.md)。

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
