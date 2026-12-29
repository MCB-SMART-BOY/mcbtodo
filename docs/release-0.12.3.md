# mcbtodo 0.12.3 · 保留原讨论，另试一版

本版核心配套 [Rust SDK 0.16.0](client-sdk.md#会话接续)、[Desktop 和 Android 0.16.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)。核心 0.12.0 至 0.12.3 使用相同的 SQLite 工作区格式和 IPC 13。命令行参数不变，已有的 0.12 系列工作区可沿用原目录。

## 会话如何接续

假如校对员想比较两版字幕，可以在第一轮回复后分出新会话，保留原讨论。分支复制所选文字和说话者信息，工具记录、原生程序上下文、计划与批准留在原处。再次提问前，重新选择接收方，逐项核对要分享的内容。

- 每个会话最近保留 100 条消息。需要长期回看时，可按会话启用[较早正文](client-sdk.md#选择是否保留较早正文)。默认关闭，只保存之后移出近期记录的合格文字。暂停保留旧内容，清除会删除这份正文及遗漏计数并停止保留。这份本机记录不会自动发给模型。
- Linux 的原生 Agent 连接可附上已审阅的文字或静态 PNG。每轮最多四份。发送前复核权限、项目和接收方。接收方不支持图片时，请决定是否更换程序或移除图片。
- 使用前台 Codex 时，可回答本轮追问，在程序允许时补充说明，查看该轮实际报告的用量、耗时和重试情况。补充已被接收仍要核实执行结果。若程序提前退出或回复未确认，先查原程序、工具影响和工作区回执，避免重复发送。

## 升级和回退

1. 核对当前工作区、服务路径和未决请求。停写后按[迁移指南](migration.md)备份并核实恢复路径。[本机设置和会话](settings.md)与工作区数据分开保存。
2. 在[发行目录](../distro/README.md#按平台安装)选择相同架构的程序。缺件时请保留原组合。Linux 需重启[实际提供服务的核心](../deploy/systemd/README.md)。在 Windows 上核对桌面程序加载的私有核心。
3. 检查 `mcbtodo --build-info` 和 `mcbtodo-desktop --build-info`。两者的 `workspace_ipc` 应为 `13`，`workspace_contract` 应为 `segments-v2.plan-set-v2.vault-v1.errors-v1`。使用 IPC 12 或更早版本时，先读[跨协议更新说明](release-0.12.md#升级和回退)。
4. 自有客户端将 `mcbtodo-client` 锁定为 `=0.16.0` 后重新编译。既有 `ask_checked` 仍可用。会话分支与本地历史需要 `interactive`，原生附件与轮次交互另需 Linux 和 `native-agent`。连接和回执练习可按[独立示例](../examples/sdk-daily/README.md)运行。
5. 若需回退，先停写并确认升级后的新增提交和请求结果，按[历史组合](compatibility.md#历史组合)恢复配套程序。旧版不提供本次新增的 SDK 接口，也不会继续保留较早正文。不要用旧备份覆盖新写入。

## Android

Android 0.16.0 的版本码为 9，随应用内置核心。请在 [Desktop 发行页](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases)核对 APK、来源记录和校验表，同包名、同正式签名才能覆盖旧版。若要求降级、卸载或新建工作区，先停止并核对[原应用与备份](../apps/android/README.md)。Linux 专有的原生 Agent 连接不适用于 Android。
