# 升级到 mcbtodo 0.2.3

[发行包与校验文件](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.2.3) · [安装渠道](../distro/README.md) · [备份与试恢复](migration.md)

此页只记录 0.2.3 发行包的行为。文中的编号用于识别当时的存储输入。后续主线允许直接替换契约，升级前以目标发行说明及试恢复结果为准。已批准的[根 Scope 格式](vault-standard.md)尚未在这个发行包中实现。

## 升级顺序

1. 记下当前版本、安装路径和时区。核对未结束的业务批次和工作流。停止 Daemon，暂停外部编辑与同步。
2. 用原版本备份，在新目录试恢复。**另外保管需要的日计划、撤回记录、键位、保存视图和 Codex 配置**。外部 Vault 另行备份。见[备份范围](storage-and-sync.md)。
3. 从同一渠道更新 `mcb`、`mcbtodo`、`mcbtodo-daemon` 和 `mcbtodo-worker`。IPC 与状态格式有变化，避免混用版本。先在副本验证。
4. 核对 [systemd 的 ExecStart](../deploy/systemd/README.md)，再启动服务。用 `mcb doctor --json`、`mcb workbench`、`mcb timer status --json` 核对环境、今日安排和计时，最后恢复外部同步。

正常打开会检查数据库结构。符合条件的完成日志从 v1 或 v2 升至 v3，工作流库从 v1 升至 v2，专注库使用 v1。既有数据库未标版本或结构无法确认时，先保留原件，按[存储规则](storage-and-sync.md)处理。确需退回时，先封存并对账升级后的新增事实。旧程序只使用升级前备份的独立副本。

**升级程序与转换工作项可以分开。** Task、WorkUnit 与原生 WorkItem 可以共存。先做[迁移预演](migration.md)，需要时再审批选定项。含原生工作项或独立时间块的库会被投影 v1 拒绝。

## 这次修复了什么

- Vault 读取结束时显式释放共享锁。并发子进程继承文件描述符时，后续编辑或迁移恢复也能及时申请写锁。真实的并发读写仍受锁约束。
- TUI 延迟检查跟踪大纲刷新使用的组合 Views 查询。大型 CLI 命令分支按需加载，以适应 Windows 默认栈大小。

## 0.2 系列的使用入口

[日常工作台](daily-loop.md)支持捕获、排期、查阻塞、完成与解锁。[共享计划](day-plans.md)让 Agent 提交草案，用户按差异调整和采纳。外部编辑会使过期批准失效。[日历](calendar.md)支持工作时段、空闲窗口与独立时间块。[工作流](workflows.md)包含调度、审批、Worker 监督和效果回执。图服务使用 [Meros 0.3 Runtime](meros-runtime.md)。

Linux 归档含四个命令、用户服务和许可。17 个公开 crate 使用 0.2.3。[桌面预览](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.2.3/docs/gui-daily.md)与完整测试样例从仓库源码运行。
