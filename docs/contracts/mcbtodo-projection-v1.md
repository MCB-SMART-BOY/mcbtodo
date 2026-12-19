# mcbtodo 只读投影快照契约 v1

> 状态：v1 规范，随 mcbtodo 仓库以 Apache-2.0 发布。基线实现与测试在仓库 `crates/vault/src/projection.rs` 及 `apps/mcbtodo` CLI 测试中。  
> 本契约是**数据规范**，不是可写交换协议、共享 Rust ABI 或同步协议。消费者必须独立实现校验与导入，不依赖 mcbtodo 的 Rust 类型。

## 1. 定位与范围

本契约规定如何从一个 mcbtodo Markdown Vault 取得一份**只读、带版本、完整**的图投影快照。

明确不包含、也不允许通过本契约写回：

- Meros `StoreId`、`ObjectId` 或任何 Store 内部结构；
- Markdown 正文、标题和自由文本；
- Task/CalendarEvent 的 recurrence 规则展开、occurrence 生成算法或任何时间计算；
- Workflow 运行态、attempt、approval、schedule、交付追踪和运行证据（`evidence`）；
- 通知 outbox、focus 会话、完成事件日志（`.mcbtodo-events.sqlite3`）或 SQLite 执行域；
- Vault 写回路径、双向同步、增量 diff 或事务控制接口。

依赖方向固定：

```text
mcbtodo Vault/domain → mcbtodo 只读导出器 → 快照文件 → 独立消费者/Meros 适配器
```

- mcbtodo 导出器不依赖 meros，也不新增任何对 meros 的 Cargo 依赖；
- 消费者不依赖 mcbtodo crate，只依赖本契约、JSON Schema 和一致性向量；
- 第一阶段不建立共享 crate，不修改 meros-core。

快照是**经过复核的读取**（verified read），不是与外部编辑器线性一致的全局事务。外部编辑器可以绕过 Vault 写锁；契约不宣称实时一致。

## 2. 权威与数据域矩阵

| 数据域 | 一期权威源 | 是否进入 v1 快照 | 说明 |
| --- | --- | --- | --- |
| Project / Task / WorkUnit | Vault 文档 | 是 | 六类文档及其静态引用关系 |
| CalendarEvent / Reminder / InboxEntry | Vault 文档 | 是 | 只投影白名单字段和引用 |
| 业务 UUID | Vault 文档已持久化的 ID | 是，作为 `id` 和 `refs.target_id` | 外部稳定身份；不转换为 Meros ID |
| Task occurrence | Vault 中实际物化的独立 Task 文档 | 是，作为普通 Task 实体 | 使用持久化 UUID，不重算 v5 UUID |
| 静态依赖关系 | Vault 文档的 `project_id`、`parent_task_id`、`depends_on`、`occurrence.template_id`、`target_id` | 是 | 只出现在所属实体的 `refs` 中 |
| Workflow revision 标识 | Vault WorkUnit 文档的 `workflow_revision` | 是，作为不透明字符串属性 | 不是 Meros Store Revision，不参与并发控制 |
| SQLite 执行域（run/attempt/approval/schedule） | 应用 SQLite | 否 | 一期不持有；不参与快照 |
| 完成事件日志 | Vault 根 `.mcbtodo-events.sqlite3` | 否 | 事件事实，不能由投影重建 |
| focus | 应用 SQLite | 否 | 运行时状态 |
| 通知 outbox | 应用/平台存储 | 否 | 不进入快照 |
| 身份映射与投影目录 | 消费者适配器 | 否（消费者自有） | 不写入 Vault，不进入快照 |
| 关系/图投影 | 本契约 | 派生缓存 | 消费者可整体丢弃并重建 |

只有一条写入方向：应用写 Vault/执行存储，导出器只读，消费者只接收快照。不存在消费者写回 mcbtodo 的路径。

## 3. 快照布局与序列化

快照目录只包含两个文件：

```text
snapshot-dir/
  manifest.json
  records.ndjson
```

- 编码为 UTF-8；JSON 使用紧凑形式，无额外空白；
- `manifest.json` 以单个换行符（LF）结尾；
- `records.ndjson` 每条记录占一行，行尾为 LF；空快照时 `records.ndjson` 为零字节；
- 字段顺序固定由结构化序列化决定；对象中字段顺序与本文列出的顺序一致；
- 记录按 `(kind, id)` 的 ASCII/UTF-8 字节序升序排列；`sources` 按 `path` 字节序升序排列；
- 时间只以规范化字符串形式进入契约，不要求消费者解析时间语义；实现不得依赖本地时区或当前时间决定记录内容。

### 3.1 manifest

`manifest.json` 字段顺序及约束：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `contract` | string | 固定为 `"mcbtodo.projection"` |
| `contract_version` | integer | 固定为 `1` |
| `vault_id` | string | Vault 显式身份，规范小写 UUID 字符串 |
| `snapshot_id` | string | `sha256:<64位小写十六进制>`，计算方法见第 6 节 |
| `observed_at` | string | 观察时间，RFC 3339 UTC（`Z` 结尾，可含小数秒）；由显式输入确定，未指定时使用导出时刻 |
| `exporter` | object | `{"name":"mcbtodo","version":"<mcbtodo版本>"}` |
| `sources` | array | `{path, sha256}` 列表，覆盖快照中每个源 Vault 文档；`path` 为相对 Vault 根的 POSIX 路径，`sha256` 为源 Markdown 文件实际字节的小写 SHA-256 |

`sources` 只包含被投影的六类 Vault 文档（`projects/*/project.md`、`projects/*/tasks/*.md`、`projects/*/units/*.md`、`calendar/*.md`、`reminders/*.md`、`inbox/*.md`），不包含锁文件、身份元数据、SQLite 文件、正文之外的临时文件或非 Markdown 文件。

每类来源路径数必须与对应 kind 的记录数相同。消费端对非法来源路径和数量不符的清单报告 `invalid_manifest`。v1 未声明路径与 UUID 的逐条对应关系。若生产端同时漏掉源和记录，消费端无法仅凭清单发现，必须在遍历 Vault 时拒绝不完整输入。

`source.sha256` 是逐文档摘要，仅用于来源核对；它不是 Vault 全局 revision，也不是 Meros Revision。

### 3.2 记录

每条 NDJSON 记录字段顺序固定：

```json
{"kind":"mcbtodo.task/v1","id":"<uuid>","attributes":{},"refs":[{"rel":"project","target_kind":"mcbtodo.project/v1","target_id":"<uuid>"}]}
```

记录只有四个顶层字段，顺序为 `kind`、`id`、`attributes`、`refs`。`refs` 元素字段顺序为 `rel`、`target_kind`、`target_id`。

- `kind`：六类 Vault schema 之一；
- `id`：规范小写 UUID 字符串（带连字符、8-4-4-4-12 格式）；
- `attributes`：该 kind 白名单字段的固定对象；每个白名单字段始终出现，无值时为 `null` 或 `[]`；
- `refs`：该实体拥有的引用关系；关系只出现在所属实体的 `refs` 中，快照不包含独立关系记录或关系表。

## 4. `vault_id` 与 Vault 元数据

Vault 身份显式持久化在 Vault 根目录的独立元数据文件 `.mcbtodo-vault.json`：

```json
{"schema":"mcbtodo.vault/v1","vault_id":"11111111-1111-4111-8111-111111111111"}
```

规则：

- `vault_id` 是随机生成的 UUID（每次显式初始化生成），**不根据 Vault 绝对路径、设备或目录名生成**，因此移动 Vault 后身份不变；
- 仅通过显式初始化入口创建（CLI `mcbtodo projection init-vault-id`）；初始化时获取 Vault 独占写锁，必要时创建锁文件。创建身份时使用同目录临时文件、同步和 no-replace 原子发布。
- 已存在且有效的元数据文件不被覆盖；已存在但格式、schema、字段或 UUID 非法时拒绝；
- 只读导出读取该文件；文件缺失时导出失败（诊断码 `missing_vault_id`），**绝不自动创建**该文件或任何其他 Vault 文件；
- Vault 元数据文件不是业务文档，不进入 `sources` 或记录。

## 5. 实体、属性白名单与关系映射

### 5.1 身份与引用

- 外部身份键为 `(vault_id, kind, id)`；
- 同一快照内 `id` 全局唯一（六类文档之间也不得重复），对应主体为 Vault 文档 UUID；
- UUID 必须以规范小写字符串输出和校验；大写、无连字符或带花括号等形式不符合契约；
- 每个引用包含 `rel`、`target_kind`、`target_id`；`target_id` 必须指向当前快照中存在的实体且实际 kind 必须等于 `target_kind`；
- 所有引用目标缺失时整份快照拒绝（`dangling_ref`）；不创建占位对象，不做部分导入；
- 关系不单独物化，也不在实体 `attributes` 中重复保存引用 ID。

### 5.2 六类实体

| kind | attributes 白名单（字段顺序） | refs 规则 |
| --- | --- | --- |
| `mcbtodo.project/v1` | `status`, `active_period`, `deadline`, `tags` | 无 |
| `mcbtodo.task/v1` | `status`, `priority`, `active_period`, `deadline`, `tags` | 必有 `project`；有 occurrence 时追加 `template` |
| `mcbtodo.work-unit/v1` | `status`, `priority`, `estimated_minutes`, `deadline`, `time_blocks`, `workflow_revision`, `tags` | 依次为 `project`、`parent_task`，随后按源文档顺序的 `depends_on` |
| `mcbtodo.calendar-event/v1` | `when`, `availability`, `tags` | 无 |
| `mcbtodo.reminder/v1` | `schedule` | 有 `target_id` 时一条 `target` |
| `mcbtodo.inbox-entry/v1` | `captured_at`, `tags` | 有 `project_id` 时一条 `project` |

各字段语义：

- `status`、`priority`、`availability`：沿用 Vault schema 的小写枚举字符串（例如 `active`、`in_progress`、`high`、`busy`）；默认值在导出时已展开为显式值；
- `active_period`：`null`，或 `{"kind":"date_span","start":"YYYY-MM-DD","through":"YYYY-MM-DD"}`，或 `{"kind":"date_time_span","start":"<RFC3339>","end":"<RFC3339>","timezone":"<IANA>"}`；
- `deadline`：`null`，或 `{"kind":"date","value":"YYYY-MM-DD"}`，或 `{"kind":"date_time","value":"<RFC3339>","timezone":"<IANA>"}`；
- `tags`：字符串数组，保留源顺序；
- `when`：与 `active_period` 相同的日期跨度或时刻跨度结构；
- `estimated_minutes`：非负整数或 `null`；
- `time_blocks`：`{when:{start,end,timezone}, availability}` 数组，保留源顺序；时间字段为规范化 RFC 3339 字符串；
- `workflow_revision`：不透明字符串或 `null`；消费者不得将其当作 Meros Revision 或并发令牌，也不得校验其内部格式语义；
- `schedule`：按 Vault 已持久化定义序列化的 `once` 或 `recurring` 对象；导出器只原样输出，不展开或计算 occurrence；
- `captured_at`：规范 RFC 3339 时间字符串。

### 5.3 关系 `refs` 规则

| 源字段 | `rel` | `target_kind` | 所属实体 |
| --- | --- | --- | --- |
| `project_id` | `project` | `mcbtodo.project/v1` | Task、WorkUnit、InboxEntry（非空时） |
| `parent_task_id` | `parent_task` | `mcbtodo.task/v1` | WorkUnit |
| `depends_on[]` | `depends_on` | `mcbtodo.work-unit/v1` | WorkUnit，按源列表顺序逐项导出 |
| `occurrence.template_id` | `template` | `mcbtodo.task/v1` | 物化为独立文档的 occurrence Task |
| `target_id` | `target` | `mcbtodo.task/v1` 或 `mcbtodo.work-unit/v1` | Reminder，按目标实际所属类型标注 |

约定：

- Task occurrence 作为独立 Task 实体原样导出，使用其 Vault 文档中持久化的 UUID；导出器**不重新计算 v5 UUID**，也不展开 recurrence 模板；
- Task 的 `recurrence` 字段和 CalendarEvent 的 `recurrence` 字段不进入白名单属性，不输出规则，也不生成日历 occurrence；
- `evidence`、标题与 Markdown 正文不进入一期通用契约；
- `workflow_revision` 只作为 WorkUnit 的字符串属性，不产生关系。

## 6. `snapshot_id` 计算与确定性

序列化顺序固定如下：

1. 构造摘要视图（digest view）对象，字段顺序为：
   `contract`, `contract_version`, `vault_id`, `observed_at`, `exporter`, `sources`（不含自引用的 `snapshot_id`）；
2. 使用与 `manifest.json` 相同的紧凑 JSON 序列化得到其 UTF-8 字节 `manifest_digest_bytes`；
3. 计算：

```text
snapshot_id = "sha256:" + lowercase_hex(
    SHA-256(manifest_digest_bytes || 0x0A || records.ndjson 的实际字节)
)
```

4. 发布 `manifest.json` 时，在 `vault_id` 与 `observed_at` 之间插入 `snapshot_id` 字段，字段顺序固定为：
   `contract`, `contract_version`, `vault_id`, `snapshot_id`, `observed_at`, `exporter`, `sources`，末尾追加单个 LF。

影响 `snapshot_id` 的输入：`vault_id`、`observed_at`、`exporter.name`、`exporter.version`、`sources` 的路径与摘要，以及 `records.ndjson` 的每个字节。相同 Vault 内容、相同 `vault_id`、相同 `observed_at` 和相同导出器版本下，记录与 `snapshot_id` 完全稳定；修改任意一个业务文档、元数据或观察时间都会改变 `snapshot_id`。

`records.ndjson` 的字节由固定字段顺序、固定记录排序和规范化值决定；消费者验证时按上述公式重新计算，不要求对任意 JSON 做规范化重排。

## 7. 身份、墓碑与 generation

- 外部键 `(vault_id, kind, business_uuid)` 是跨重建的稳定业务身份；Meros `ObjectId` 可变且不进入契约；
- 一期快照是全量集合，不包含显式删除/墓碑记录；与同一 `vault_id` 的上一完整快照相比，某外部键不再出现即表示实体已删除，消费者在自身映射目录中将其标记为墓碑并移出当前 generation；
- 消费者必须整体切换 generation：在暂存 Store/generation 中完成构建、校验与引用解析后原子切换当前指针；失败时删除暂存结果，保留旧 generation，不部分更新；
- `snapshot_id` 作为幂等键：相同 `snapshot_id` 再次导入视为幂等重放；
- 业务 UUID 不得复用；不同 `vault_id` 属于不同命名空间，不共享映射身份；
- 删除墓碑、generation 和映射目录属于消费者运维元数据，不写入 Vault。

## 8. 校验、兼容性与未知项

消费者必须在修改当前投影之前完成全部校验；失败时保留旧 generation。

### 8.1 未知内容

- 未知 `contract` 或 `contract_version`（不是 `mcbtodo.projection` / `1`）：拒绝整份快照，诊断 `unsupported_contract_version`；
- 未知 `kind`：v1 严格拒绝整份快照，诊断 `unsupported_kind`；不得猜测语义；
- manifest 或记录顶层、`refs` 项、`exporter`、`sources` 项中的未知字段：v1 拒绝，诊断 `invalid_manifest` 或 `invalid_record`；
- `attributes` 中未来增加的未知可选属性：消费者可以忽略或保留原文，但**不得据此生成引用、关系或写入语义**；v1 导出器只输出白名单属性；
- 未知 `rel` 或 `target_kind`：诊断 `invalid_reference`。

### 8.2 版本与兼容

- 契约主版本位于 `contract_version`；记录类型版本位于 `kind` 的 `/vN`；
- 在 v1 内增加无关系语义的可选 `attributes` 字段属于兼容变更，需同步更新本规范、Schema 和样例；消费者应忽略未知属性；
- 修改已有字段含义、删除必填字段、改变引用关系语义或改变记录必填结构，必须提升记录版本（如 `/v2`）并提升契约主版本；
- 契约规范和 Schema 的所有权属于 mcbtodo 公开仓库；消费者按版本号与一致性样例如实实现。

## 9. 约束执行点与诊断码

| 约束类型 | 一期执行点 | 消费者职责 |
| --- | --- | --- |
| 领域约束（状态、引用合法性、UUID、DAG 等） | mcbtodo Vault 现有解析与校验 | 不复制业务规则，不写回 |
| 契约结构约束 | 导出器和消费者 | 版本、必填字段、UUID 格式、唯一键、引用可解析 |
| 图结构约束 | 消费者适配器及 Meros 关系校验 | 关系端点存在、类型/元数符合注册 Schema |
| 投影一致性 | 消费者 | 全有或全无、generation 原子切换 |

诊断码：

| 诊断码 | 含义 |
| --- | --- |
| `unsupported_contract_version` | `contract` 或 `contract_version` 不受支持 |
| `unsupported_kind` | 记录 `kind` 不受支持 |
| `invalid_manifest` | manifest 结构、字段或类型非法 |
| `invalid_record` | 记录结构、属性或字段非法 |
| `duplicate_external_id` | 快照中出现重复业务 UUID / 外部键 |
| `dangling_ref` | 引用目标不存在于当前快照 |
| `invalid_reference` | 引用结构、关系名或 `target_kind` 与实际目标不符 |
| `snapshot_digest_mismatch` | `snapshot_id` 与 manifest 摘要视图及记录实际字节不一致 |
| `missing_vault_id` | 导出时 Vault 元数据缺失 |
| `invalid_vault_id` | Vault 元数据格式、schema 或 UUID 非法 |
| `vault_metadata_write_failed` | 显式初始化 Vault 元数据写入失败 |
| `invalid_vault_document` | Vault 文档解析或领域校验失败（非重复/悬空类） |
| `unstable_vault` | 有限次重试后读取仍不稳定 |
| `vault_lock_failed` | 现存 Vault 写锁打开或等待失败 |
| `invalid_snapshot_target` | 输出目标路径非法或父目录不可用 |
| `snapshot_publish_failed` | 暂存或原子发布快照失败 |

CLI 错误输出包含诊断码；例如 `mcbtodo: dangling_ref: ...`。

## 10. 导出流程、锁与原子发布

1. 解析并规范化 Vault 根目录；读取 `.mcbtodo-vault.json`，缺失或非法立即失败，不创建任何文件。输出路径同样规范化（包括尚不存在的目标与符号链接）后必须位于 Vault 之外且不得是 Vault 的祖先目录；等于、位于或包含 Vault 根目录时以 `invalid_snapshot_target` 拒绝，不创建或替换任何目录。
2. 若 Vault 根已存在 `.mcbtodo-vault.lock`，只读打开并获取共享锁（协作读取）；**不创建锁文件**，不打开或写入 `.mcbtodo-events.sqlite3`。如有 `.mcbtodo-plan.pending` 则停止捕获，先在原库执行 `vault recover-plan`。若捕获期间首次出现锁文件，丢弃该次结果。
3. 执行[完整覆盖检查](../vault-markdown.md)，连续两次核对业务路径集合、原始字节与根身份。两次扫描不一致时等 5 ms 再试，总计最多三组双读。持续不稳定或首尾身份变化返回 `unstable_vault`。遇到无效或不完整的输入直接失败。对稳定输入执行 YAML、领域、全库引用和 DAG 校验。可复用逐字节相同的文档，复用范围受根路径、身份和时区约束。
4. 按第 5 节映射记录，按第 6 节计算 `snapshot_id`。导出器用 UUID 类型生成小写规范文本，再校验全局唯一和引用完整性。
5. 在输出目标的同父目录临时目录中写入 `manifest.json` 和 `records.ndjson`，逐文件同步并同步临时目录；目标不存在时以 no-replace 重命名原子发布。目标已存在且为目录时，Linux/Android/Apple 使用原子目录交换替换并清理旧目录；其他平台先把旧目录重命名为同父目录备份，再把暂存目录重命名到目标，成功后删除备份，任一步失败恢复旧快照（若恢复本身也失败，旧快照保留在备份路径并在错误中报告）。任何失败都不会留下半成品或破坏旧快照。
6. 导出过程不写 Vault 业务文档、锁文件、SQLite 或任何 Vault 内文件；除显式初始化元数据外，Vault 文件集合和字节保持不变。

## 11. 机器可读文件、样例与向量

- JSON Schema：`docs/contracts/schema/manifest-v1.schema.json`、`docs/contracts/schema/record-v1.schema.json`
- 完整样例（由 `tests/fixtures/projection-vault` 导出）：`docs/contracts/vectors/valid/complete-snapshot/`
- 一致性向量：`docs/contracts/vectors/`（说明见 `docs/contracts/vectors/README.md`），包含合法样例与重复 UUID、悬空引用、未知版本、未知 kind、摘要不一致等非法样例
- 测试夹具 Vault：`tests/fixtures/projection-vault/`

导出命令示例：

```sh
mcbtodo --vault tests/fixtures/projection-vault --timezone UTC projection init-vault-id
mcbtodo --vault tests/fixtures/projection-vault --timezone UTC projection export \
  --output /tmp/mcbtodo-snapshot --observed-at 2026-11-20T00:00:00Z
```
