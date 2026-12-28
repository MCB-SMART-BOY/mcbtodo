<a id="mcbtodo-projection-v1-consistency-vectors"></a>

# 验证只读投影快照 v1

要让另一个工具读取 Markdown Vault 的快照，先确认它能接受空库，也能拒绝一份摘要正确却引用了不存在对象的快照。这里提供同一组输入和预期诊断，便于把自己的读取器与[只读投影契约](../mcbtodo-projection-v1.md)逐项核对。快照没有写回接口，也不包含工作流运行记录。

## 先用现有测试对照

从完整检出的仓库根目录，用 Rust stable 执行以下命令。测试只读仓库中的样本，无需个人数据、Daemon 或数据库。

```sh
cargo +stable test --locked -p mcbtodo-vault --test projection_contract
```

预期 `3 passed`。第一个用例遍历两个有效样本，第二个比对五种无效样本的结构结果和诊断，第三个检查额外字段和 UUID 格式。若报找不到测试或文件，先确认当前检出有 `crates/vault/tests/projection_contract.rs` 和本目录，单独的 crate 和已发布的 0.12.0 构建源码包都没有齐备的样本与 Schema。

## 接入自己的读取器

一次传入一个**样本目录**，例如 `docs/contracts/vectors/valid/complete-snapshot`。`valid/` 与 `invalid/` 仅用于分组。每个样本含 `manifest.json` 和 `records.ndjson`，分别按[清单 Schema](../schema/manifest-v1.schema.json)和[记录 Schema](../schema/record-v1.schema.json)检查。结构合法后，还要按契约检查标识唯一性、引用和快照摘要。比对时保留原字节，格式化 JSON 或改变换行会干扰摘要检查。

<a id="valid"></a>

## 应当接受

| 样本 | 预期 |
| --- | --- |
| [完整快照](valid/complete-snapshot/manifest.json) | `valid/complete-snapshot` 来自合成的 `tests/fixtures/projection-vault` |
| [空快照](valid/empty-snapshot/manifest.json) | `valid/empty-snapshot` 有零条记录，`records.ndjson` 长度为零 |

<a id="invalid"></a>

## 应当拒绝

| 样本 | 结构校验 | 契约诊断 |
| --- | --- | --- |
| `invalid/duplicate_uuid` | 通过 | `duplicate_external_id` |
| `invalid/dangling_ref` | 通过 | `dangling_ref` |
| `invalid/unsupported_contract_version` | 拒绝 | `unsupported_contract_version` |
| `invalid/snapshot_digest_mismatch` | 通过 | `snapshot_digest_mismatch` |
| `invalid/unknown_kind` | 拒绝 | `unsupported_kind` |

除专门测试摘要不符的目录外，四个反例都保留了正确的 `snapshot_id`。若它们只报摘要不符，先检查读取时是否改写了字节、混用了两个目录的文件。不要为通过测试重新生成样本。

[回到手册](../../README.md)
