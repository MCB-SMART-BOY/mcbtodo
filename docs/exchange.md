# 在两个库之间交换什么

| 要交付的内容 | 命令 | 接收方需要 |
| --- | --- | --- |
| 静态关系图 | `projection export` | 能读取[投影契约](contracts/mcbtodo-projection-v1.md)的图消费者 |
| 原生 WorkItem 的完整 Markdown | `sync export` | 目标库、已有的关联项目、人工确认 |
| 已发生的 WorkUnit 完成事件 | `vault completion-events --logical` | 目标库中完成前的原文 |

这三种操作都不会转移 Scope 的写入权。完整换机请用[工作区备份](migration.md)。独立迁移 Scope 所需的边界引用、授权和交接证明见[目标格式](vault-standard.md)。传递前检查内容和接收方。离线包可能包含私有正文。

## 导出只读投影

[投影契约、Schema 和样例](contracts/mcbtodo-projection-v1.md)定义六类文档的静态图。原生 WorkItem 和独立时间块会让导出失败。快照不含正文、证据、Meros ID、周期展开、通知、执行态或完成日志。

在仓库根目录准备临时副本。`init-vault-id` 会写入 `.mcbtodo-vault.json`，已有身份的库可以跳过。导出只读业务数据。

```sh
trial=$(mktemp -d)
cp -R tests/fixtures/projection-vault "$trial/vault"
mcbtodo --vault "$trial/vault" --timezone UTC projection init-vault-id
mcbtodo --vault "$trial/vault" --timezone UTC projection export \
  --output "$trial/snapshot" --observed-at 2026-11-20T00:00:00Z
```

成功后检查 `manifest.json` 和 `records.ndjson`。复现快照 ID 要固定源数据、导出器版本与观察时间。省略 `--observed-at` 时取当前 UTC 时间。

导出器尝试持有已有共享锁，连续复核业务路径、原文和根身份。遇到 `unstable_vault` 时先暂停并发写入。遇到 `missing_vault_id` 时检查身份。遇到 `duplicate_external_id` 或 `dangling_ref` 时核对编号和引用。快照在同级临时目录中校验后原子发布。

## 离线交换原生 WorkItem

`mcbtodo sync export` 按 UUID 选择要交换的原生 WorkItem。显式列出所选项所需的原生
父项和前置依赖。接收方需已拥有同 UUID 的关联 Project。导出包含所选 WorkItem
的完整 Markdown，请核对内容后手动传递包。

```bash
mcbtodo --vault "$SOURCE" sync export --id "$PARENT" --id "$CHILD" --id "$PREREQUISITE" > work-items.json
mcbtodo --vault "$DESTINATION" sync preview work-items.json
# 核对包内 Markdown 和预览中的 UUID、revision 与操作，再复制 confirmation。
mcbtodo --vault "$DESTINATION" sync apply work-items.json --confirm "$CONFIRMATION"
```

后续导出用 `--base work-items.json` 引用上一次共同确认的版本。目标端已经独立修改的
记录会阻止整个批次。发布依赖文件系统的原子目录操作，首轮实际验收在 Linux 上完成。
[协议范围、错误与中断恢复](storage-and-sync.md#offline-logical-workitem-exchange)

## 离线升级 Markdown 完成日志

仅在旧 Markdown 库的 `.mcbtodo-events.sqlite3` 为 v1、v2 或缺少日志身份的早期 v3 时需要转换。日常查询、写入与快照校验不会升级旧日志。该命令与单根 SQLite 工作区的 `mcbtodo upgrade` 分开使用。

1. 停止服务和其他写入者，另存整份库，包含隐藏文件和回滚日志。
2. 运行 `mcbtodo --vault 目录 vault upgrade-completions`。预览在临时副本上执行转换，检查表结构、事件、修订摘要和待提交记录对应的 Markdown。原库保持不变。
3. 预览显示 `requires_upgrade: true` 并核对源版本后运行 `mcbtodo --vault 目录 vault upgrade-completions --apply`。命令取得写锁，在同一事务中重新检查并转成 v3。已有身份的 v3 只做校验，报告 `applied: false`。缺少日志不会创建新日志。
4. 用 `mcbtodo --vault 目录 vault completion-events --after 0` 核对事件。序号和已知来源保持不变，v1 不补造设备号。待提交事件仍按原文或已发布文档的摘要恢复。遇到不一致时转换回滚，保留现场并核对同一次备份中的文档与日志，勿单独替换数据库。

## 手动交换完成事件

`mcbtodo vault --help` 列出项目、任务、工作单元和时间块的写入命令。`vault bind-workflow` 绑定发布摘要，`vault complete --unit UUID --evidence RUN_UUID:STEP` 在验收时附加运行步骤引用。只有状态为 `succeeded` 的已记录步骤可作为证据，失败、跳过或格式异常的 trace 会被拒绝。`vault completion-events` 以 JSONL 输出 Vault 中已提交的 WorkUnit 完成事件。

`mcbtodo vault completion-events --after 0` 分页输出最多 64 条记录，每条包含 `sequence`、`observed_revision` 和 `event`。CLI 直接完成和应用完成提案会记录 `origin_device_id`，旧事件可能缺少该字段。后续页将最后一条的 `sequence` 传给 `--after`。空输出表示当前没有更新。游标仅适用于同一个本地事件日志。安装身份和备份规则见 [存储与同步模型](storage-and-sync.md)。

使用 `mcbtodo vault completion-events --after 0 --logical` 导出版本化事件。每行的 `envelope` 携带事件 UUID、工作单元 UUID、来源、观察到的 revision 和完成证据。`sequence` 位于外层，只能用于继续读取该 Vault 的日志。

可在另一份 Vault 手动回放可信的导出记录。目标 WorkUnit 必须保留完成前的 Markdown，导入不会触发工作流。导入逐条提交，遇到冲突会报告行号，已导入的事件可以安全重试。自动同步、设备授权和冲突合并仍在规划中。详见[存储与同步模型](storage-and-sync.md#manual-completion-import)。

```bash
mcbtodo --vault /path/to/source vault completion-events --after 0 --logical > completions.jsonl
mcbtodo --vault /path/to/destination vault import-completion-events < completions.jsonl
```

有关来源、去重和设备状态的约束见[存储与同步](storage-and-sync.md)。

[返回文档目录](README.md)
