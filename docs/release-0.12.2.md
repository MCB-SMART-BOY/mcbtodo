# mcbtodo 0.12.2 · 在不同程序中使用同一个本机模型服务

核心 0.12.2 配套 [Desktop 和 Android 0.15.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases) 及 [Rust SDK 0.15.0](client-sdk.md)。0.12.0、0.12.1 和本版的 SQLite 格式相同，工作区协议均为 IPC 13。已有工作区无需转换或新建。

## 本机程序怎么选

在 Linux 上，Codex、OpenCode 和 Pi 可以共用一个本机模型服务地址。先选程序，再选已有地址，为该程序指定模型。比如同一服务提供两个模型，Codex 可以用其中一个编写代码，Pi 可以用另一个整理笔记。模型和默认选择分别保存。改地址前先核对哪些程序也在使用它，保存后重新选择连接。解除一个程序的绑定不会删除其他绑定。

- 在同一工作区世代和同一用户下，原来分别为 Codex 和 OpenCode 保存的同址服务会合并显示。首次保存时才写入[新的设备配置](settings.md)，旧文件保留。切回旧程序时，它只看到原设置。
- Pi 使用受限的单轮文字连接。Codex 和 OpenCode 的本机项目模式保留原生工具审批。个人登录、服务地址和自动执行各有独立的授权条件，详见[连接和权限](scope-shell.md#连接-opencode-和-codex)。
- 开发者更新 SDK 后重新编译，按[绑定本机模型服务](client-sdk.md#绑定本机模型服务)读取并展示受影响的程序。在 Windows、Android 和未启用 Linux 原生 Agent 的构建中，设置调用会返回不支持。

## 升级和回退

1. 核对程序位置、当前工作区与未决请求。若上次写入结果不明，请先用原身份[查询回执](error-contract.md)。停止写入，按[迁移指南](migration.md)保留可恢复的副本。
2. 从[发行目录](../distro/README.md#按平台安装)选用 Linux 或 Windows 的同架构程序，支持 x86_64 和 aarch64。所需附件没有列出时先保留原组合。Linux 上重启[原服务](../deploy/systemd/README.md)后检查实际路径。Windows 上核对桌面加载的核心。
3. 运行 `mcbtodo --build-info` 和 `mcbtodo-desktop --build-info`。两者的 `workspace_ipc` 都应为 `13`，`workspace_contract` 都应为 `segments-v2.plan-set-v2.vault-v1.errors-v1`。仍在使用 IPC 12 或更早程序时，请先看[跨协议更新](release-0.12.md#升级和回退)。
4. 要回退，请先停写，按[历史组合](compatibility.md#历史组合)还原原来配套的程序。新产生的工作和回执需要先核对，避免用旧副本覆盖新写入。

## Android

正式版 0.15.0 的版本码为 8，内置核心。从 [Desktop 发行目录](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)下载同版 APK、来源和摘要。核对[证书、包名和设备要求](../apps/android/README.md#核对安装包)后，原正式版可直接覆盖安装。若系统提示卸载或降级，请停止。预览版与 Lab 需先迁出数据。
