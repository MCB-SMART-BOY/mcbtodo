# 我该装哪一版，原来的库还能用吗？

先分开确认三件事。**程序配对**看工作区协议与完整契约。**已有数据**看实际目录、清单和历史。**安装来源**看对应仓库、标签、架构和附件摘要。只知道版本号无法决定能否搬库。

## 当前组合

| 你在哪儿工作 | 需要的程序 | 启动和核对 |
| --- | --- | --- |
| Linux 终端 | [核心 0.12.6](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.6) | 同一个 `mcbtodo` 提供命令行、TUI、MCP 和服务。单进程先试[影展](first-project.md)，跨进程时再启动 `serve` |
| Linux 桌面 | 核心 0.12.6 和 [Desktop 0.17.2](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases) | 核实[服务实际路径](../deploy/systemd/README.md)，更新服务后重启。远端客户端还要核对 [TLS 和具名会话](scope-authorization.md#同机跨账号与跨设备) |
| Windows | 同架构的核心 0.12.6 和 Desktop 0.17.2 | [Desktop MSIX](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/distro/windows/README.md) 自带核心。使用终端时另装 CLI。工作区放在应用目录外的本机 NTFS 卷上。桌面启动私有子进程 |
| Android | [Android 0.17.2 正式签名 APK](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.17.2) | 已包含核心，数据保存在手机。GPUI 0.12.0、0.13.0、0.14.0 和 0.15.0 先导出、核验备份再[同签名覆盖](release-0.12.6.md#android)。旧原生版与预览版先[核对应用 ID](../apps/android/README.md) |
| 自己编写客户端 | [mcbtodo-client 0.17.2](https://crates.io/crates/mcbtodo-client/0.17.2) 和核心 0.12.6 | 重新编译。先做[只读连接](client-sdk.md)，再试写入和丢回执后的恢复 |
| 可选邮件来源 | [mcbmail 0.2.0](https://github.com/MCB-SMART-BOY/mcbmail/releases/tag/v0.2.0) | Linux 上由[资料服务](vault-sources.md)单独授权。资料协议与工作区 IPC 分开检查 |

官方桌面发行只覆盖 Linux 和 Windows 的 x86_64、aarch64。Android 单独配套。Mac 用户请继续按原标签核对[核心 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0) 与 [Desktop 0.13.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.13.0) 的同架构文件，新版不再提供 Mac 安装包。

从各平台[发行目录](../distro/README.md#按平台安装)下载实际列出的文件。没有列出对应版本时请保留原组合，不要拿其他版本的包替代。本文所指 IPC 是进程间访问工作区的协议。对将要使用的**实际文件**运行下列命令，只有命令行时只查第一项。

```sh
mcbtodo --build-info
mcbtodo-desktop --build-info
```

两端 `workspace_ipc` 均应是 `13`，`workspace_contract` 均应为 `segments-v2.plan-set-v2.vault-v1.errors-v1`。系统包还需提供同一契约的依赖。若有一端不同，停止尝试写入。检查用户服务、PATH、桌面程序旁和 `MCB_RUNTIME_DIR` 指向的实际安装。核心和图形端有时要在同一包管理事务中升级，见 [Arch 示例](../distro/aur/README.md#升级到-ipc-13)。

## 已有工作区

1. **还在用旧版时**，核对账号、路径、根、世代和未确认的请求。把原程序、配置与未经改动的完整工作区保留下来。停写并按旧版本说明备份，验证备份能恢复，再换程序。
2. **确认库的类型**，按下面一行选路径。看到意外的“创建工作区”提示先退出，原库可能仍在另一个目录。
3. **换版后**，先读 `workspace head` 和几项已知工作，复查共享权限、原请求回执和计划差异。原地打开和恢复到新目录的世代规则不同。

| 现有数据 | 应采取的操作 |
| --- | --- |
| 核心 0.12.0 至 0.12.5 的正常 SQLite 工作区 | 沿用原目录，无需转换。切换前核对程序版本和原会话中的未决请求 |
| 核心 0.11.0 的正常 SQLite 工作区 | 沿用同一目录，保留原根、世代和提交记录。无需 `upgrade`。旧计划证明已失效，重新审阅选中行和阻断项 |
| 更早的 SQLite 库或预览格式 | 对照[可识别格式](release-0.12.md#可转换的-sqlite-工作区)，仅对支持的来源执行[离线转换到空的新目录](migration.md#升级旧-sqlite-工作区)。未知格式停止，不改清单 |
| 当前 SQLite 库的快照 | [恢复到新目录](migration.md#单根-sqlite-换机演练)会保留根身份，开启新世代。重新授权、签发会话，只让一份副本接纳后续写入 |
| 原始工作文件是 Markdown | 先看[独立文件库](daily-loop.md)和[该模式的备份](migration.md#默认-markdown-工作区)。SQLite 工作说明里的 Markdown 正文不改变库的类型 |

若升级后已经产生新写入，保全两边再对照，不要拿旧副本覆盖现状。[回退步骤](release-0.12.6.md#升级和回退) · [结果未明怎么处理](error-contract.md)

## 历史组合

只在核对旧安装与其原始副本时查这里。下表列出常见配对，其他版本见[历次发行](README.md#历史发行说明)。每行指向当次的说明。

| 核心 | SDK | Desktop | 工作区 IPC |
| --- | --- | --- | --- |
| [0.12.5](release-0.12.5.md) | 0.17.1 | 0.17.1 | 13 |
| [0.12.4](release-0.12.4.md) | 0.17.0 | 0.17.0 | 13 |
| [0.12.3](release-0.12.3.md) | 0.16.0 | 0.16.0 | 13 |
| [0.12.2](release-0.12.2.md) | 0.15.0 | 0.15.0 | 13 |
| [0.12.1](release-0.12.1.md) | 0.14.0 | 0.14.0 | 13 |
| [0.12.0](release-0.12.md) | 0.13.0 | 0.13.0 | 13 |
| [0.11.0](release-0.11.md) | 0.12.0 | 0.12.0 | 12 |
| [0.10.1](release-0.10.1.md) | 0.11.1 | 0.11.1 至 0.11.4 | 9 |
| [0.9.1](release-0.9.1.md) | 0.10.1 | 0.10.1 | 5 |

[本次变化](release-0.12.6.md) · [手册目录](README.md)
