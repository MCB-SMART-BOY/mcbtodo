# 端口与适配器

从一个在生产路径上运行的业务调用者提取能力。查看 [ports](../../crates/ports/src/lib.rs) 和[架构](../../docs/architecture.md)。端口表达稳定输入、身份、修订、生命周期、并发、超时、取消、错误与幂等语义。数据库连接、SQL、Unix socket、厂商请求和终端布局放在对应适配器。证明真实实现和测试替身服从同一外部契约。

- 应用持有选择和审批规则。传输确认对端身份，宿主在数据交换前授权。测试读写独立期限、部分消息、超限、消费者断开和重启。
- Daemon 管理队列与有界槽位。检验槽位占满时不能提前领取下一次外部执行或预留预算，确定的本地状态转换仍可推进。每个槽位独立取消、回收和核对结果。
- 存储以事务与恢复要求划分。只有后端具备必要原子操作时才启用依赖该保证的流程。
- 设计 Vault 端口时沿一项业务意图追到持久回执与读者游标。若上层必须分别调用多个保存方法才能维持一个不变量，先收拢提交边界。Meros 的局部 ID、Runtime 版本和 SQL 行号留在适配器内。
- 按需评估 Clock、Scheduler、FileWatcher、AtomicFileWriter、ProcessController、ServiceSupervisor、WorkspaceLayout、CredentialProvider、SecretStore 和 AuthSession。优先级、跨资源配额与资源选择是抽取调度接口的候选依据。
