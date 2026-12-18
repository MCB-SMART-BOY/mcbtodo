# mcbtodo 设备迁移与验收交接

```sh
git clone --branch migration/device-20261130/checkout https://github.com/MCB-SMART-BOY/mcbtodo.git
```

- [新机恢复指南](restore.md) 包括工具、隔离 Vault、GUI／TUI 启动和私有 bundle 恢复。
- [开发路线图](sources/roadmap.md) 保留 Phase 0–8、§18 指标及五条用户旅程。[验收原件净化版](sources/phase0-8-acceptance.md) 记录同一联合提交的验收要求。[Chief 工作笔记](sources/chief-roadmap.md) 保留基线、依赖和历史判断。
- [Orca 时间线](timeline.md) 包含 62 个事项、状态事件、两次项目 Run 的 95 条任务、依赖、派工与交付主题。[机器可读索引](orca-index.json) 记录采样状态。
- [Git refs](refs.md) 和 [机器可读清单](refs.json) 对应原 SHA、公开 SHA、工作树、阶段和净化路径。运行 `bash .agents/migration/verify-refs.sh` 核对 GitHub refs。
- [证据、复跑与续接](evidence/README.md) 对应关键决策、阶段候选、可验证结论和待验范围。
- [GitHub 恢复抽检](verification.md) 记录实跑命令、退出状态和复核时点。

`main` 的 Phase 0 源基线是 `a429008d03c11e425aaf3b9b6039a5a93baa5244`。迁移入口以该基线为父链，包含主工作树的 GPUI 桌面代码 `2263a0e1167c48678025e57be58195a49dd41b7a` 和交接文档。TUI 联验、独立排程 CLI、逻辑同步及其他阶段候选有各自的 ref。正式 Phase 0–8 总验收 #33 需要构建一个联合 SHA 并在该 SHA 上复跑门禁。

公开 refs 保留可直接发布的原 SHA。含主机路径或原始压缩日志的历史在 `migration/device-20261130/public/` 保存重建副本。`wip/` 保存早期快照和未提交证据。`recovered/` 保存两个曾交付但无本地分支指向的提交。清单中的 `already-reachable` 指原 SHA 可从现有公开 ref 到达，`already-at-ref` 指同名远端 ref 上已有该对象。每个标为 `rebuilt` 的原始提交及完整历史由私有 bundle 保存。

采样时模型为 `benthany2/gpt-6.2-sol high`。项目的 Orca 原件、历史审核细节和二进制证据通过权限为 `0600` 的私有包转移。源工作树初始与末轮状态、样本时间和校验字段见 `refs.json`。
