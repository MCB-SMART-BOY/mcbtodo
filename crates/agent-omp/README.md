# mcbtodo-agent-omp

本包对照 [Oh My Pi 19.9.0 的 RPC 服务](https://github.com/can1357/oh-my-pi/blob/v19.9.0/packages/coding-agent/src/modes/rpc/rpc-mode.ts) 实现 v2 握手、帧上限协商、分片接收和回执关联。宿主用 `prepare` 准备临时目录和已选择的回环模型，用 `OmpIo` 对接进程。需要保留文字上下文时，每个程序进程使用独立的 `OmpSession`。

`/tools` 和 `/context` 只查询程序。回复结束、提问结果和停止回执各自核对。受限文字模式禁用工具、自动发现和上下文文件。该版本仍会尝试解释某些以 `@` 开头的路径，适配器在发送前打断此类匹配。工作台所附材料由宿主另行核对。

```sh
cargo +stable test --locked -p mcbtodo-agent-omp
```

上游许可见 [upstream-license.txt](src/upstream-license.txt)。
