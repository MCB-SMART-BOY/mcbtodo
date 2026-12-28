# mcbtodo 0.12.1 · 更新核心与图形客户端

**已经使用 0.12.0 的 SQLite 工作区可以原地更新。** 先停写、备份并核对回执。两个版本使用相同的工作区格式与 IPC 13，无需为这次更新转换数据库。

## 选择程序

- 终端、TUI、MCP 与常驻服务使用[核心 0.12.1](../distro/README.md#按平台安装)。例如在 Linux 上用 Rust stable 安装，运行 `cargo install --locked --version '=0.12.1' mcbtodo`。安装前先核实原程序来自哪个包管理器，避免两份程序争用同一个命令。
- 图形客户端与 Android 安装包见 [Desktop 发行目录](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)。本次配对为 Desktop 0.14.0。Linux、Windows 各提供 x86_64 和 aarch64 两种架构。需要的附件尚未列出时，请保留原组合。
- Mac 新版停止官方构建和分发。核对旧安装请使用[核心 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0) 和 [Desktop 0.13.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.13.0) 原有的包与校验文件。[自行构建](engineering.md#在-mac-上编译核心)需自行验证。
- Rust 客户端使用 [mcbtodo-client 0.14.0](client-sdk.md)。开发者可以先运行[双窗口练习](../examples/sdk-daily/README.md)，核对回执和撤回。五个独立基础包继续使用 0.12.0，SDK 与图形客户端保持相同主、次版本。

## 本机程序怎么选

在 Linux Desktop 的本机所有者窗口，可以让应用从 PATH 找到 Codex 或 OpenCode，也可手动指定可信程序的绝对路径。核对显示的实际程序和项目目录后再发起提问。项目模式使用当前用户的本机环境，保留程序自身的工具授权和审批。切换程序或项目后应重新核对材料。详见[本机项目与一次性问答](agent-programs.md)。

使用 SDK 的桌面应用可通过 `Desk::supports_project_program_selection` 判断当前构建是否提供手选入口，再用 `Desk::review_agent_project_at` 核对指定程序。该能力不会替成员、远程请求或后台任务启动本机 Agent。

## 升级和回退

1. 记下当前程序位置、工作区和原请求编号。停止服务和所有写入，保留备份并[试恢复](migration.md)。有未确认的写入先用原身份[查回执](error-contract.md)，不要根据界面超时重复提交。
2. 按[配对表](compatibility.md)更换同一架构的程序。Linux 重启服务后核对[实际路径](../deploy/systemd/README.md)。Windows 使用本地 NTFS 卷，确认桌面加载的配套核心。核对 `mcbtodo --build-info` 和 `mcbtodo-desktop --build-info` 的 `workspace_ipc` 均为 `13`，`workspace_contract` 均为 `segments-v2.plan-set-v2.vault-v1.errors-v1`。
3. 确认工作区身份与计划内容再继续操作。仍在使用 IPC 12 或更早的程序，请先看[跨协议更新](release-0.12.md#升级和回退)。
4. 回退时先停写，两端一起还原到原来的安装和对应副本。若新库已经有写入，请保留两边的记录和回执，先核对差异。不要用备份直接覆盖正在使用的库。

## Android

Android 0.14.0 的版本码为 7。签名 APK 内置本地核心，不需要电脑服务。请从 [Desktop 发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)选择同一版本的 APK、来源记录和摘要。先核对签名与包名，再按[升级与换机说明](../apps/android/README.md)操作。同包名正式版保留原应用和数据，预览版与 Lab 先迁出。系统提示卸载或降级时请停止。
