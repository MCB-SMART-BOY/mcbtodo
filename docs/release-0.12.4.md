# mcbtodo 0.12.4 · 使用本机模型接续会话

本版配套 [Rust SDK 0.17.0](client-sdk.md) 和 [Desktop 0.17.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.17.0)。工作区仍用 IPC 13 和 `segments-v2.plan-set-v2.vault-v1.errors-v1`。从 0.12.3 升级无需转换 SQLite 工作区。

## 四种 Agent

在 Linux 打开[程序与模型](agent-programs.md)，为 Codex、OpenCode、Pi 或 OMP 选择本机服务和模型。同一个服务可供多个程序使用，每个程序独立选模型。安装和登录仍由各自程序管理。

- Codex 通过 app-server 处理线程、增量、审批和中断。使用回环服务时，规划指令和权限说明合并为一条开发者消息，兼容只接受一条初始系统消息的模型模板。原程序账户和本机项目的启动方式不变。
- OpenCode 使用 ACP 的命令与会话更新，Pi 使用自身的 RPC，OMP 使用 RPC v2。Pi 和 OMP 需按会话选择是否接续文字。切换程序后以新接收方报告的能力为准。
- 回复中断时先核对程序记录和工具结果。恢复连接不会自动重新发送提问。若服务忽略某些工具类型，文字回复正常也不能确认这些工具可用。

使用 SDK 的应用可按[客户端指南](client-sdk.md)核对候选、接续和停止回执。Linux 原生接入使用 `native-agent` 特性，默认客户端仍只连接工作区服务。

## 升级和回退

1. 先停写、备份并试恢复，核对工作区身份和最新提交。按[安装指南](../distro/README.md)更新核心与桌面，重新启动已有的服务。
2. 用 `mcbtodo --build-info` 和 `mcbtodo-desktop --build-info` 核对 IPC 与工作区契约。自有客户端可锁定 `mcbtodo-client = "=0.17.0"` 并重新编译。
3. 回退前核对新写入和未确认请求，保留当前副本与备份，再恢复[上版组合](release-0.12.3.md)。旧客户端不能提供本版新增的程序能力。更早工作区先查[兼容说明](compatibility.md)。

## Android

Android 0.17.0 使用版本码 10，随应用内置核心。安装前在 [Desktop 发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.17.0)末尾按文件名核对 APK，原始来源在 `SHA256SUMS.json` 中。只有同包名、同正式签名才能覆盖升级。请先[导出并核对备份](../apps/android/README.md)，遇到卸载或降级提示时停止。Linux 本机 Agent 进程不随手机应用分发。
