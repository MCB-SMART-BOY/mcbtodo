# mcbtodo 0.8.0 · 独立升级核心

核心 0.8.0 首次实现工作区契约 4。桌面 0.9.0 使用 crates.io 的 [mcbtodo-client 0.9.0](https://crates.io/crates/mcbtodo-client/0.9.0)。已有 0.7.x SQLite 工作区无需转换格式。首次切换请同时更换仍使用 IPC 3 的客户端和服务，此后可在同一契约下单独更新核心。

## 版本规则

| 要判断的事 | 依据 |
| --- | --- |
| 本地核心能否执行 SDK 的建库、启动和维护命令 | `mcbtodo --build-info` 返回程序身份、构建版本和 `workspace_ipc`。SDK 核验程序身份和契约，版本供诊断。 |
| 能否连接工作区 | 传输层逐帧检查协议，握手核对工作区种类、身份与所需能力。凭据、根、世代和写入回执继续单独校验。 |
| Linux 包能否共同安装 | 核心提供 `mcbtodo-workspace-ipc-4`，桌面依赖此能力。DEB、RPM 和 Arch 均可独立升级核心或桌面。 |
| 桌面与 SDK 能否一起构建 | 主版本和中版本相同，补丁独立。桌面清单精确锁定所用的 SDK。通过 `mcbtodo-desktop --build-info` 可查看实际链接版本及所需契约。 |
| 发行文件是否可信 | 校验对应仓库、发行标签、提交、平台、构建来源和摘要。下载验证所选的版本只约束本次测试或发行输入。 |

[工作区契约](../crates/protocol/src/wire.rs)同时覆盖外部客户端所用的本地命令、消息格式和可观察语义。更改其中任何一项导致既有调用不再成立时，提升契约并同步切换消费者。只优化实现或更新依赖时保留契约号。Worker 私有协议仍为 2，服务与 Worker 仍来自同一核心映像。

SDK 不再导出 `CORE_VERSION`。外部程序使用 `WORKSPACE_IPC`、`SDK_VERSION` 及 [SDK 的连接和宿主 API](client-sdk.md) 进行探测。不要自行比较核心版本字符串或重试结果未知的写入。客户端不会协商回旧协议。

## 启动与退出

- Linux 可仅安装核心。使用 `mcbtodo serve` 或 [systemd 用户服务](../deploy/systemd/README.md)。桌面可连接现有服务，也能在需要时启动本地核心。
- Windows 的 [Desktop MSI](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases) 默认安装私有核心，直接从开始菜单启动。要单独更新核心时，在安装界面取消 Private core，按[独立核心说明](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/distro/windows)选择核心目录。
- macOS 把 `mcbtodo` 放在 `mcbtodo-desktop.app` 旁，Windows 便携版把 `mcbtodo.exe` 放在 `mcbtodo-desktop.exe` 旁。也可将 `MCB_RUNTIME_DIR` 设为核心所在目录的绝对路径。同一进程内的窗口共享私有管道，最后一个窗口关闭时释放工作区。Windows SQLite 工作区要求本机 NTFS。
- macOS 和 Windows 不提供 Linux 的常驻服务、Markdown 服务、外部 Agent 或桌面内旧库升级与恢复。Windows 核心无备份和恢复命令。完整平台说明见[安装指南](../distro/README.md)。

## 升级核心或 SDK

1. 用原客户端核对未决写入，退出所有使用该库的应用，停止旧服务。保留原程序和完整工作区，在支持的系统上[验证备份](migration.md)。
2. 比较两个程序 `--build-info` 的 `workspace_ipc`。若契约相同，只需替换计划升级的包。跨契约升级应一起更新两端。重启服务或重开桌面，确认工作区与已保存数据。
3. 如需回退，先停止写入。仅在没有新提交或未决请求时恢复原程序与原快照。已有新写入时保留当前数据并查询回执，避免旧副本覆盖新历史。

## 复验

[0.8.0 的混合版本测试](https://github.com/MCB-SMART-BOY/mcbtodo/blob/1e782c84d405013072c53289b67ca7e3e43bec10/apps/mcbtodo/tests/sdk_mixed.rs)检查不同契约的双向拒绝，以及同一会话跨核心更新后的回执和去重。用 [Linux 打包流程](../distro/README.md#linux-组合包)复验正式发行件及独立升级。临时补丁构建只用于测试，不能上传为发行件。
