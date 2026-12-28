# 两个项目共享关键词的隔离回归

两个项目和一项未分配工作都含有 `retry-backoff`。全库检索应返回五项，限定 Atlas Cache 的项目 UUID 后应只剩两项。用这个对照检查项目筛选，避免把其他项目或未分配工作的标记带进结果。

在完整 Git 检出的根目录用 [Rust stable](../../../CONTRIBUTING.md#在本地运行) 运行以下测试。只读仓库样本，查询使用临时副本，无需建立真实 Git 项目、启动服务或联系 Agent。

```sh
cargo test --locked -p mcbtodo-application --test workspace_contracts a_scoped_query_excludes_same_keyword_hits_from_other_projects_and_unassigned_items -- --exact
```

应看到 `1 passed`。[测试](../../../crates/application/tests/workspace_contracts.rs)先按[清单](manifest.json)检查 [Vault](vault/) 和 [Git 源树](git-sources/)中列出的文件摘要，再用同一时刻查询两次。全库响应必须能检出其他项目的标记，限定项目的响应和[固定任务输入](agent/agent-job.json)均不得包含这些标记。这个检查只验证样本筛选与预制输入，不证明实际发送给外部程序的内容。

若摘要有差异，先查失败路径和当前检出是否匹配。两个 Git 源树按增量保存，先查 `commit-2`，未列出的文件再查 `commit-1`。请在干净检出重测，保留原清单供对照。

真实 Git 历史构建及原始回放方式见[历史夹具](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/tests/fixtures/phase7-case5)，[验收记录](../../../evidence/phase7-case5-fixture/report.md)保留当时的结果。[完整产品设计与计划](CASE5_PLAN.md)保留未落地的方向。
