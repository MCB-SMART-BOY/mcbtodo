# mcbtodo-agent-pi

本包直接与 [Pi 1.12.0 的 RPC 模式](https://github.com/earendil-works/pi/blob/v1.12.0/packages/coding-agent/docs/rpc.md) 交互。`PiLaunch` 生成受限文字运行所需的模型设置和参数。宿主实现 `PiRpc`，负责进程、逐行读写、超时、取消和权限核对。

`PiLaunch::run` 处理一次提问。用户明确选择保留文字上下文时，宿主可在同一子进程中使用 `PiSession`。请求受理和回复结束可能以任意顺序到达，两者都要核实。`/session` 调用 `get_session_stats`，只查询当前 Pi 进程。独立模式下本次新进程不会拥有上一轮的统计。

离线测试用受控事件检查确认乱序、请求号不匹配、会话变化和只读命令。

```sh
cargo +stable test --locked -p mcbtodo-agent-pi
```
