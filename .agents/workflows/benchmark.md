# 选择能改变决策的实验

先根据问题选一个入口，用 `--help` 查看当前参数。

| 决策 | 实验 | 主要对照 |
| --- | --- | --- |
| 合并程序对安装和启动的影响 | `cargo xtask bench release-comparison`、[桌面帧测量](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行) | [发行对照](../../docs/release-0.7.md#复验入口)。保留每轮 JSONL、构建身份和测试条件。分别测程序体积、冷暖启动、服务内存、Worker 就绪、沙箱结果、首屏和提交后的可见更新 |
| 委托改变了多少成本 | `cargo xtask bench scope-shell --samples 24`，加 `--authority` 测无关授权规模 | [Scope Shell](../../docs/scope-shell.md)。单列查询、提交、拒绝、切换、进程和撤销，注明临时目录所在文件系统与构建配置 |
| 调整一项工作需要重读多少内容 | `cargo xtask bench workspace-board --samples 12`，加 `--mcp` 检查真实协议 | [工作台](../../docs/workspace-desk.md#工作台测量)。分开报告持久写、预览、增量、全量、跨日、编码与传输。比较多次草稿后每次返回的摘要数量 |
| 常驻后工作量与什么相关 | `cargo xtask bench workspace-resident --samples 5` | [单根多读者](../../docs/workspace-resident.md)。控制无关工作和扇入扇出，分开测量持久化、变化发布、视图追赶、跨日与重启。加 `--cli` 对照每次打开与常驻服务 |
| 单根受管提交与重启的成本 | `cargo xtask bench workspace-commit --samples 5` | [真实 SQLite 工作区](../../docs/workspace-commit.md)。区分无关工作、完成批量及实际解锁数量，单列同步、重开与重试 |
| 业务提交与恢复耗时在哪里 | `cargo xtask bench publication`、`commit-models`、`plan-recovery` | 见[提交测量](../../docs/vault-commit.md)，分开看业务响应、决议落盘、完整投影和恢复 |
| 连续写入与落后消费者如何影响存储 | `cargo xtask bench authority`、`authority-recovery` | 对照 SQLite 与追加日志的[实验路径](../../docs/vault-authority.md)。核对追赶、检查点、压缩与中断位置，单列尚未覆盖的真实业务成本 |
| 批量提交能否消除重复核对 | `cargo xtask bench done-batch` | 逐项与批量，核对最终解锁及完成事件 |
| 原生工作项查询的时间花在哪一层 | `cargo xtask bench work-query --units 1024 --samples 3` | 比较全量重建、已载入快照、IPC 与 CLI。核对五个预设和标签搜索的顺序及分页 |
| 调整一条前置影响多少工作 | `cargo xtask bench dependencies` | 比较不同图形的提交、首次读取、补丁重放与独立重载。`live-graph` 单测适配器 |
| 同版本结果是否值得共享 | `cargo xtask bench runtime` | 串行、并发读者和所有者分区 |
| 重启应保留哪种状态 | `cargo xtask bench recovery` | 恢复与完整载入，额外核对外部编辑和损坏后的回退 |

查看[分段成本](../../docs/vault-stages.md)和[批量完成](../../docs/done-batch.md)时记下历史基线。复用旧数据前核对输入来源、版本、计时边界。缺失的对照需要单独设计。特别区分实际 CLI 管道与进程内业务提交。
