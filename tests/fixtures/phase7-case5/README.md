# 两个项目共享关键词的隔离回归

运行 `cargo test --locked -p mcbtodo-application --test workspace_contracts`。输入来自 [Vault](vault/) 与 [Git 源树](git-sources/)。测试按清单核对已列出的内容摘要，并使用冻结时间做两次查询。全域查询须命中其他项目及未分配项。限制到 Atlas Cache 后，结果必须只含指定 UUID，响应与任务输入均不得泄漏另外两组的标记。

这个测试覆盖查询范围与样本内容。真实 Git 历史构建及原始回放方式见[历史夹具](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/tests/fixtures/phase7-case5)，[验收记录](../../../evidence/phase7-case5-fixture/report.md)保留当时的结果。[完整产品设计与计划](CASE5_PLAN.md)保留未落地的方向。
