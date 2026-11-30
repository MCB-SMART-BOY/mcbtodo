# GitHub 恢复抽检

2026 年 11 月 30 日，Linux AArch64，Rust 1.100.0。使用 HTTPS 将迁移入口 `193881045b5a718434b63c64805926e2d3407da1` 克隆到独立工作目录。构建复用本机 Cargo 依赖缓存，目标目录位于私有迁移工作区。

| 验证 | 结果 |
| --- | --- |
| 清单与远端 | `git ls-remote` 校验 75 条清单 ref，另核对迁移入口 SHA。GitHub 默认分支 `main` 与 `v0.1.0` tag 均与迁移前一致。 |
| `.agents` 与工作区 | `cargo xtask agent validate` 退出 0。`cargo xtask check` 的格式、Clippy 与 740 项测试通过。 |
| 示例 Vault | `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate` 退出 0。 |
| GUI | `cargo run --locked --offline -p mcbtodo-gui -- --help` 构建并退出 0。 |
| Phase 8 同步 | 从 GitHub 的 `6c36d33a4b9b270861bcd993894b40b99c8e8c3e` 运行 `cargo test --locked --offline -p mcbtodo --test logical_sync`，双 Vault 实际 CLI 测试通过。 |
| Phase 4 排程 | 从 GitHub 的 `a94b8cb8ba0a489faa280be45de30e34d77df512` 锁定离线构建 CLI、Daemon 与 Worker。随后以 Bun 运行 `evidence/phase4-scheduling-product/replay.mjs`，真实 CLI 回放退出 0。 |
| 独立 TUI 日历修复 | 从 GitHub 的 `bfe3384f4d91db3f8a382d34e45b79062a51db78` 运行 `cargo test --locked --offline -p mcbtodo-tui calendar_tests`，48 项通过。 |
| Phase 2、3、8 证据 | 全新克隆可读取 Phase 2 联验报告、Phase 3 的 18 个证据和脚本文件、Phase 8 Linux 安装报告及回放脚本。 |
| 私有 Git 恢复 | `git bundle verify`、在独立 Git 仓库从 bundle 抓取、`git fsck` 和关键原 SHA 校验通过。Phase 3 原始快照恢复后的 staged、unstaged、untracked 文件状态与源采样一致。 |

迁移采样结束于 **2026 年 11 月 30 日 14:05:46 UTC+08:00**。14:11:21 复核全部源工作树，业务内容、索引树及 HEAD 与迁移采样一致。主检出最终树 `5f952514b791afc53d1f14babcf0974ec036f761` 与首轮采样相同。#59、#60 的派工已成功退出，事项表仍显示进行中。源工作树没有被切分支或重写索引。

真实桌面、macOS、Windows 与 #33 的正式联合 SHA 全量回放，按证据索引列出的边界继续验证。
