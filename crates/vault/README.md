# mcbtodo-vault · 打开工作区，管理正文和恢复

`workspace::Workspace` 为 SQLite 工作区取得独占访问权。`open` 检查已有根，`create` 创建新根。正文先保存为不可变对象，再由提交决定是否可见。仅凭目录里出现文件就认定工作已经更新，会把中途失败的材料算进结果。

独立 Markdown Vault 另有读取、迁移与只读投影路径。先确认源格式，再用对应的备份与恢复流程。在新的空目录试恢复，保留原目录。下例验证未发布的正文不会形成部分提交。

在 Linux 完整检出的 [mcbtodo v0.12.6](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.6) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-vault --lib unpublished_content_does_not_create_a_partial_decision
```

[识别已有数据和试恢复](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.6/docs/migration.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.6/crates/vault/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.17.2)
