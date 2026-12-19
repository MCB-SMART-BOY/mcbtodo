# 评估边界

按[实际调用路径](../../docs/architecture.md)检查业务判断和持久化责任。关注 default Vault 与显式外部库的差异，跨客户端复用工作区决策。列出短期可删除的代码、受影响的使用者和迁移风险。

评估图服务时比较同版本多个读者、跨过一次排队写入、日期变化和外部覆盖。即时查询需要看见最近修改，后台防抖不能吞掉其他读者尚未消费的变化。检查故障是否会把提交成功误判成可重试。参考[并发用例](../../crates/application/tests/concurrent_views.rs)和[捕获策略](../../docs/vault-capture.md)。

涉及未来目标时核对[设计](../../docs/design.md)与[设计资料](../../docs/standards/README.md)。Vault 格式与 Scope 语义走[专项评审](vault-design.md)。分别写出当前证据、已经批准的约束、候选实现、可反驳的验收条件和放弃条件。实施见[架构演进](architecture-evolution.md)。
