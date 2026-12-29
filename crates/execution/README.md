# mcbtodo-execution · 让 Linux 工作流使用获准的执行方式

`agent` 在调用提供方前检查具体能力和发布版本，`sandbox` 和 `workflow_script` 处理脚本执行环境与结果。发布后修改脚本要重新核对授权。Desktop 手工选本机项目属于会话功能，两者使用不同的启动流程。

发生断线时先查执行记录。错误提示可能被翻译，程序不能从提示词猜测是授权拒绝还是发送后失联。下例检查传输错误分类不依赖错误文案。

在 Linux 完整检出的 [mcbtodo v0.12.2](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.2) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-execution --lib transport_classification_does_not_infer_policy_state_from_error_text
```

[核对能力和发布版本](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/docs/agent-adapter.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.2/crates/execution/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.15.0)
