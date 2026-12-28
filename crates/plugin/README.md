# mcbtodo-plugin · 实现一个通过标准输入输出交换消息的 Agent

先读 `HostMessage::Hello`，用 `PluginMessage` 声明支持的版本和能力。收到 `Execute` 后按相同请求编号返回结果。协议 v1 的每帧是 4 字节大端长度和至多 16 KiB 的 JSON 正文。可直接用 `read_host_message` 和 `write_plugin_message`。标准输出只写协议帧。

例如主机用发布摘要核对授权，插件只需要获准的输入。下例逐字节验证握手和执行，确认授权用的 revision 没有被发给插件。

在 Linux 完整检出的 [mcbtodo v0.12.1](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.1) 仓库根目录验证，应看到此用例通过。

```sh
cargo +stable test --locked -p mcbtodo-plugin --test protocol exchange_uses_the_v1_wire_contract_and_omits_revision
```

[选择 stdio 插件](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.1/docs/agent-adapter.md) · [本包源代码](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.1/crates/plugin/src) · [应用开发用 Rust SDK](https://crates.io/crates/mcbtodo-client/0.14.0)
