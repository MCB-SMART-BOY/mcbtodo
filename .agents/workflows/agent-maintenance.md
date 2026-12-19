# 修改开发助手

先确认变更属于共享规则、客户端差异、角色、工作流或复用技能。仓库入口只负责定位，具体功能写在一处。历史资料与交接记录只能按需查阅。

1. 用小写字母、数字和连字符命名。在 [registry.toml](../registry.toml) 注册，在[目录](../README.md)用对应名称和路径建立链接。每个工作流声明一个角色和可选的默认技能。
2. 技能文件使用 `skills/<名称>/SKILL.md`，头部依次为分隔行、`name`、单行 `description` 和分隔行。正文给出 mcbtodo 特有的操作、反例和证据要求。名称与目录一致。
3. 检查 `cargo xtask agent list` 和 `cargo xtask agent validate`。运行 `cargo test --locked -p mcbtodo-xtask --test agents`。覆盖误路由、缺失文件、无关上下文泄漏和真实客户端参数边界。
4. 以 `cargo xtask agent prepare --harness generic --workflow review` 检查实际提示。改动路由后替换工作流名称复查，确认 `review` 与 `audit` 未加载默认技能，`vault-design` 加载只读评审角色与 Vault 技能。不要把 `prepare` 的缓存或私有任务正文提交到仓库。
5. 核对共享规则、上下文索引与真实文档的分工。具体领域标准只在文档中定义。角色和文字无法创建系统权限，`validate` 通过也无法证明说明中的业务承诺已实现。
