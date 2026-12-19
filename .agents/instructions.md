# 共享规则

- 先核对当前分支、已有修改和用户授权。写入演练使用临时 HOME 和样例副本。保护私人 Vault、配置、凭据和备份。不要覆盖其他人的修改。
- 跟随最新 stable Rust。工程工具、测试替身、基准驱动使用 Rust，入口归入 `cargo xtask`。产品接受的用户脚本和系统发行格式独立验收。
- 允许破坏性演进。每种契约只维护一个当前定义。持久事实变化须说明一次性转换、验证、切换和失败恢复，删除替代掉的路径。拒绝未知格式，避免长期双读双写、升级链和保留开关。重建缓存时保护不可重建的历史与回执。
- 先按 `docs/architecture.md` 追到实际裁决处。Meros 提供通用关系计算，mcbtodo 定义业务、持久化、权限和外部执行。进程内提交与持久化决议分别取证。
- Vault 的批准语义见 `docs/vault-standard.md`。`docs/vault-architecture.md` 是已批准的工程架构。单根实现与验收见 `docs/workspace-commit.md`、`docs/workspace-resident.md`、`docs/workspace-desk.md` 与 `docs/scope-shell.md`。现有 Markdown 转换演练见 `docs/vault-markdown.md`。先标明本次判断依据与实施范围，不能凭标准、实验或文档更新宣称已经切换。
- 按影响范围选择检查。`cargo xtask quick` 用于短反馈，`cargo xtask verify` 用于工作区验收，进程交互另跑匹配的 `smoke` 场景。报告观察结果和未覆盖原因。只在已有授权内执行外部写入。
- 引入外部材料遵循 `.agents/workflows/contribution.md` 和 `docs/licensing.md`。共享记录只放脱敏摘要与可重复执行的入口。
