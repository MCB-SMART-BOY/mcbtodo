# mcbtodo-agent-opencode

本包对照 [OpenCode 2.7.0 的 ACP 实现](https://github.com/anomalyco/opencode/tree/v2.7.0/packages/cli-rs/crates/acp/src) 和[官方子进程样例](https://github.com/anomalyco/opencode/blob/v2.7.0/packages/cli/test/acp/subprocess.ts) 实现初始化、新建或恢复会话、选择模型、正文和工具更新。每次连接只发一轮。恢复失败不会自动改为新建并重新发送。

`Host` 提供输入输出、当前目录、附件与授权。程序可以在打开会话后继续发布命令。客户端替换对应接收方的候选，并向用户展示原始参数。权限选项按本次请求提供的标识回传，用户批准一次不会自动授予后续请求权限。

```sh
cargo +stable test --locked -p mcbtodo-agent-opencode
```
