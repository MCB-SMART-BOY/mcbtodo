# 工程历史资料

本目录按原始文档保存设计讨论、尚未落地的方向、审计依据、对照实验和当时的局限。归档时仅增加阅读提示并调整相对链接。页内“当前”“下一步”或实验命令对应原始记录日期。复测新版本从右侧手册进入。

| 想回查的决定 | 原始记录 | 当前入口 |
| --- | --- | --- |
| 早期十二步和 M0–M8 验收落到哪一套库 | [原蓝图与评议](blueprint-review.md) | [统一蓝图](../blueprint-review.md) |
| 为什么这样划分服务、适配器和执行进程 | [架构与演进](architecture.md) | [架构手册](../architecture.md) |
| 各阶段完成了哪些场景，哪些目标还在规划 | [架构验收与审计](architecture-assessment.md) | [版本验收](../architecture-assessment.md) |
| 如何隔离和授权工作流中的 Agent | [适配器协议与故障实验](agent-adapter.md) | [Agent 接入](../agent-adapter.md) |
| 文档、事件、提案和执行状态如何恢复 | [存储、恢复和同步](storage-and-sync.md) | [存储边界](../storage-and-sync.md) |
| 哪些关系交给 Meros，哪些规则在业务层 | [接入原型和候选约束](meros-integration.md) | [图映射](../meros-integration.md) |
| 图服务为何使用分区和所有者线程 | [迁移与并行实验](meros-runtime.md) | [Runtime 接口](../meros-runtime.md) |
| 单图查询的大头在文件、关系还是输出 | [分阶段测量](vault-stages.md) | [复测方法](../vault-stages.md) |
| 怎样共享解析结果和视图变化 | [多消费者实验](vault-views.md) | [组合视图](../vault-views.md) |
| 怎样合并相同请求并保留写入次序 | [Daemon 执行实验](daemon-submission.md) | [服务分派](../daemon-submission.md) |
| 监听、目录元数据和持久记录各会漏掉什么 | [变化捕获实验](vault-capture.md) | [变化捕获与恢复](../vault-capture.md) |

另见[产品设计](../design.md)、[工程标准](../standards/README.md)与[文档总览](../README.md)。
