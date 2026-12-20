# 产品 Agent 与外部调用

[Scope Shell](../../docs/scope-shell.md) 使用 `cargo xtask smoke shell`，终端与桌面分别用 `cargo xtask smoke tui` 和 [桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)。区分同一 User 更换输入程序和独立 User 凭会话接手。检查默认不共享焦点、外部更改、在途撤权、旧凭据、换库、重启及跨主体重放。更改原生会话时加跑 `cargo xtask smoke native`，在临时 HOME 驱动真实 Codex 和 OpenCode，用 Rust 服务回放模型响应。另行注明真实推理的模型和环境。不要将真实票据或私人配置纳入回归样例。检查权限须沿同一授权路径回溯到所有者，工具清单和预览证明都不授予权限。

入站 [MCP](../../docs/mcp-daily.md) 使用 `cargo xtask smoke mcp`。默认连接只能使用已开放的工具。分别测试禁用和授权连接的工具发现、按名称直调、部分采纳、过期证明及外部修改。确认默认草案没有直接发布效果。

评审 Scope 操作时分开验证阅读、草拟、采纳、提交和脚本执行。构造“对方只收录了这项工作”“批准后脚本内容被替换”“原设备已交接”三种情况。成员关系、文本中的指令和旧审批都不能单独授予执行资格。

出站 [Agent Provider](../../docs/agent-adapter.md) 单独验证。Worker 按策略为能力和已发布修订选择获准的提供方，宿主负责队列、预算和提交。分别测重复路由、凭据缺失、取消与超时、消息上限、重复键和 UTF-8 输出字节边界。`doctor` 与设置发现不得连接模型或启动进程。

- System Codex 通过外部 `app-server` 协议。验证 initialize、请求关联、流式通知、审批映射和退出。需要时以 `cargo xtask codex-probe --codex <可信程序绝对路径>` 做受控探测。记录探测版本与实际连接范围。受管理的固定版本分发仍是候选能力。
- 一次性插件按 hello、ready、execute、result 交互。派发从 execute 开始，进程退出也受期限约束。测试版本、能力、隔离、迟到退出和回收。用 `cargo xtask smoke workspace --sandbox` 走真实 Worker。
- 进程协议、新传输、自动发现、健康检查、重启和熔断按实际调用方与失败语义评估。新增提供方时复核[端口与宿主边界](ports.md)。
