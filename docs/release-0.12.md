# mcbtodo 0.12.0 · 委派、核对与升级

**已经在用核心 0.11.0 的 SQLite 工作区，可以在停写备份后直接用新版打开。** 服务与客户端要一起更新。计划的审批证明已经改变，重新打开计划、核对差异后再决定是否执行。手机用户直接看 [Android](#android)。

## 这次能做什么

- **把一项工作交给成员。** 人先写清目标、允许使用的材料和验收方法，再预览指派并确认。受派成员可记录开工、结果或中止原因。审核通过后，工作仍由有权的人决定是否完成。[跟着做一次](human-led-work.md)
- **只给 Agent 一项工作的工具。** 可信宿主可以启动 [MCP 单项通道](mcp-daily.md#allow-run)。它只暴露五个工具，允许受派本人查看本项状态、开始、提交结果、中止和核对原回执。原票据仍有一般读写权限，只交付工具流。不要把票据放进 Agent 可访问的环境或项目。同一系统账号无法保证隔离。
- **在自己的项目里提问。** Linux Desktop 的本机所有者可在会话中选 Codex 或 OpenCode 和项目目录，核对材料后主动发送。程序沿用本机工作环境和自身审批。资料页 Q 和私人摘录的单次正文问答仍需受限连接。[选择连接方式](agent-programs.md)
- **查清一次写入。** 工具回报区分未发送、明确拒绝、结果未确认、已经保存但显示待更新。丢失回复后保留请求编号并查原回执。计划按原编号重新打开。先核对结果，再决定是否另作修改。[查回执和处理冲突](workspace-root.md)

## 版本与下载

| 入口 | 版本 | 安装要点 |
| --- | --- | --- |
| [核心与终端](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0) | 0.12.0 | [选平台和架构](../distro/README.md#按平台安装)，按对应 SHA-256 核对下载 |
| [Desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.13.0) | 0.13.0 | macOS 和 Windows 便携版将同架构核心放在应用旁。Windows MSI 默认含私有核心，工作区放在本地 NTFS 卷 |
| [Android GPUI](#android) | 0.13.0 | 应用自带核心，保留已安装应用及数据 |
| [Rust SDK](client-sdk.md) | 0.13.0 | 重新编译客户端，按阶段、原因和回执处理写入 |
| [可选邮件来源](https://github.com/MCB-SMART-BOY/mcbmail/releases/tag/v0.2.0) | 0.2.0 | 在支持的平台上单独启用[资料来源](vault-sources.md) |

Windows 程序和 MSI 没有发布者签名。macOS 应用使用临时签名，未经 Apple 公证。遵循设备的信任策略。Linux 支持常驻服务和外部 Agent。macOS 和 Windows 的桌面窗口在同一个进程内共享私有连接。

## 先核对程序

运行 `mcbtodo --build-info` 和 `mcbtodo-desktop --build-info`。两端 `workspace_ipc` 都应为 `13`，`workspace_contract` 都应为 `segments-v2.plan-set-v2.vault-v1.errors-v1`。混用 IPC 12 和 13 会被拒绝。使用 Linux 服务时也要核对[实际服务路径](../deploy/systemd/README.md)，更新后重新启动。

## 升级和回退

1. 在原程序中核对未决请求，记录工作区位置、根和世代。保存 `mcbtodo workspace head` 输出及需要复核的请求编号。关闭所有窗口、写入工具和服务。
2. 按[备份与恢复](migration.md)核验独立备份。保留完整旧工作区、配套文件和旧程序。备份含私人材料，放在受信任的位置。
3. 同时更换核心和客户端。0.11.0 的正常 SQLite 库沿用原目录，无需运行 `upgrade`。更早版本按[可转换的 SQLite 工作区](#可转换的-sqlite-工作区)判断。出现意外建库提示时先停下，核对路径和账号。
4. 重新打开后核对根、世代、游标、工作与回执。共享库还要核对成员及当前授权。Linux 的远端脚本逐条带上 `--require-remote` 和原会话，防止本机默认库被误用。
5. 重新查看各项计划。旧审批证明被拒绝时，检查选中行、依赖和阻断项。确认当前方案后才使用新证明。执行结果未明时先查询，切勿复用原输入试探。

尚未产生新写入且需要回退时，停掉新版，使用配套旧程序和切换前保存的完整副本。**有了新写入，先把两个版本的库分别保全。** 以新版核对最新回执和新增工作，避免以旧备份覆盖当前库，也不要让两份副本并行写入。

## 可转换的 SQLite 工作区

IPC 版本用于程序间通信。SQLite 能否打开取决于清单、数据库契约和完整历史。此版沿用 0.11.0 的 SQLite 格式和[可转换的旧格式清单](release-0.11.md#可转换的-sqlite-工作区)。仅对受支持的旧格式执行离线 `mcbtodo upgrade 源根 新根`。按[迁移指南](migration.md#升级旧-sqlite-工作区)核对新根再切换，重新授权并签发会话。未知格式保留原件，勿手改清单。Markdown 库单独使用[转换演练](vault-markdown.md)。

## Android

从 [android-v0.13.0 发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.13.0) 下载 `mcbtodo-android-0.13.0.apk`，与 `SHA256SUMS-android` 核对。一个包支持 Android 8.0 及以上 ARM64 和 x86_64 设备。手机上的工作区独立保存在本机。

从 GPUI 0.12.0 更新时，先在应用内核对未决操作并导出备份，确认已回读、条数和摘要正确，妥善保管未加密的备份。正式包名为 `io.github.mcbsmartboy.mcbtodo`，版本码从 5 升至 6。直接覆盖更新，再核对原工作区和回执。若要求卸载、签名不符或提示重新建库，立即停止，保留原应用和数据。旧原生版或预览版请先按[对应迁出说明](../apps/android/README.md)识别来源。
