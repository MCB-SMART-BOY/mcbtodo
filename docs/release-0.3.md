# mcbtodo 0.3.1 发布与切换

[GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.3.1) · [安装与校验](../distro/README.md) · [上一版](release-0.2.md)

**本文记录已发布的 0.3.1。** 开发树的[单根备份与恢复](migration.md#单根-sqlite-换机演练)和[决议确认记录](workspace-commit.md#怎样判断是否丢失提交)尚未包含在这个发行版中。0.3.0、0.3.1 使用同一 SQLite 格式，开发树已更换契约。请保留配套旧程序与完整原件，在独立新库测试开发版。尚无这两版 SQLite 根到新契约的转换器。

## 选择安装入口

- Arch Linux 的 [AUR 包](https://aur.archlinux.org/packages/mcbtodo)包含标准命令、桌面程序和应用菜单入口。桌面会话中选择 mcbtodo，确认后创建 SQLite 工作区。旧库和正在访问其他根的服务都不会被自动替换。
- GitHub 的 Linux x86_64 与 AArch64 二进制归档、Cargo 安装面向终端和后台服务。TUI、Scope Shell 和 MCP 均由 `mcb` 提供。独立 GUI 源码、锁文件和菜单入口包含在 0.3.1 自制源码归档中。
- 从 0.3.0 升级前停止旧服务并保留全部数据。单根 SQLite 格式沿用 0.3.0。首版桌面入口需要 systemd 用户会话，不会自动启用登录自启。

## 开始一次协作

在 Linux 上保持 CLI、Daemon、Worker 为 0.3.1。首次试用请跟随[隔离演练](scope-shell.md)，在新建的空 HOME 运行 `mcb workspace init 工作室`，启动 `mcbtodo-daemon` 再打开 `mcb shell`。用 `/whoami` 确认主体和范围，`/scopes` 查看目录。终端界面用 `mcb tui --chat`，桌面用 [GUI 工作台](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.3.1/docs/gui-daily.md)。

- 单根 SQLite 管理工作、Scope、文档修订和连续提交。通过 Meros Runtime 共享已提交的变化，[工作台与计划](workspace-desk.md)可跨客户端交接。
- 人与独立 Agent 都可用各自的 User。切换 `/agent` 只改变输入程序。独立身份使用专属会话和授权，可用 [MCP](mcp-daily.md) 接手。授权只覆盖指定范围，可以委托和撤销。当前信任本机程序，不提供不受信任代码的设备级隔离。
- 工作依赖使用 Meros 的增量 DAG 和保留身份的关系更新。两个 Rust 工作区均从 crates.io 解析依赖。从源码构建和安装请使用最新 stable Rust。

## 升级前先辨认数据

| 已有工作区 | 建议 |
|---|---|
| Markdown | 先保留原 Vault 和设备状态副本。0.3.0 保留 [Markdown 日常路径](daily-loop.md)。按[备份与恢复说明](migration.md)在原机核对历史和个性化设置，在独立位置试恢复。旧备份未包含的记录不能凭空重建 |
| 早期 SQLite 实验根 | 新契约拒绝不匹配的数据库。保留配套旧程序与原始目录，另建空根测试。没有自动导入或原地转换工具 |
| 新建 SQLite 根 | 核对 `mcb workspace head` 的根、世代和游标，核对工作、计划、授权与审计。Markdown 的备份、提醒和工作流仍不覆盖单根。票据和输入程序配置保留在设备上 |

外部 SQLite 工具检查请在停写后的完整副本上进行。即使只执行 `PRAGMA integrity_check`，默认连接关闭时也可能移除 WAL，0.3.0 与 0.3.1 会拒绝打开缺失 WAL 的工作区。

切换前停止旧服务和并发写入，保留完整原件。不要覆盖工作目录、混用不同程序版本、单独复制数据库主文件或删除 WAL。若需退回，先停新服务，另存新工作区及相关历史，确认新增变更已经单独保留，再使用原版程序和原件。不要让新旧服务同时写同一个根。
