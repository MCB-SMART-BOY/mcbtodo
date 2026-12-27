# 修改工具链与验证入口

在 [xtask](../../xtask/src/main.rs) 暴露命令。在 Rust 实现中处理真实路径、平台能力、临时目录和失败退出。普通检查避免外部写入。Linux 发行包、系统服务和沙箱使用各自环境单独验证。

修改 SDK 或工作区协议时运行 `cargo xtask smoke sdk`。它在独立的 Cargo 工作区检查默认特性和依赖，连接临时服务核对实际提交与丢失回复。IPC 拒绝、服务重启和桌面特性边界见 [SDK 手册](../../docs/client-sdk.md)。

根据任务选择 `cargo xtask quick`、`cargo xtask verify`、`cargo xtask ci`。覆盖受影响的成功与失败分支。改场景驱动后实际运行对应 `smoke`，核对清理与拒绝路径。修改命令参数时同步调用方、工作流与 [CONTRIBUTING](../../CONTRIBUTING.md)。

管理一次性转换时区分工程验证与产品运行入口。转换器应列明精确输入、拒绝条件、目标验证和移除时机。避免把历史格式判断扩散到每个使用者或引入额外脚本运行时。
