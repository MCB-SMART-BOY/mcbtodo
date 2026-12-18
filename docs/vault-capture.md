# Vault 变化捕获与缓存恢复

<a name="vault-变化捕获写前核对与恢复"></a>

编辑器覆盖一份 Markdown 后，下一次查询怎样找到新内容？服务先判断观察是否连续，再选择核对范围。文件通知用来缩小读取集合，写入仍需在锁内验证目标。重启后必须重新读取正文。

## 如何选择

| 使用场景 | 会话与策略 | 写前工作 |
| --- | --- | --- |
| 独立程序、离线核对、未持有连续观察 | `VaultSession::default()`，独立读用 `CaptureMode::Verify` | 完整检查目录与正文，可复用相同字节的解析结果 |
| 编辑器、独立 CLI 与 Daemon 共用库 | Linux Daemon 默认 `local_incremental()`，允许开放编辑 | 独立监听加目录清单和已知文件元数据核对，重新读取可能变化的路径 |
| 所有写入经同一 Daemon | 显式 `mcbtodo-daemon --managed-writes` 使用 `managed()` | 连续监听可靠时可免去每次全库元数据遍历。外部写入若没有发出可见事件，下一次完整核对前可能看不到 |

需要用文本编辑器、同步软件或绕开服务的本地写命令时，保持默认配置。受管理模式不阻止其他进程写入。[本地预检](../crates/vault/src/watch.rs)只信任受支持的 Linux 本地文件系统，包括 tmpfs、ext、Btrfs 和 XFS。证据不充分时回退到完整检查。

## 哪些证据足以缩小检查范围

1. [Daemon](../apps/mcbtodo-daemon/src/runtime.rs)在首次读取前注册监听。[会话](../crates/vault/src/session.rs)保留独立的预检监听，避免查询消费事件后写入失去证据。后台合并连续事件时有 120 ms 安静期，前台可以主动取走提示。
2. `Watch` 需要上次有效观察以来的全部提示。会话合并路径与已提交回执。`Committed` 用于接收同一会话已同步的结果，不会清掉随后发生的外部编辑。看到同名文件的新内容时以重新观察的正文为准。
3. 开放模式核对设备、inode、长度、修改与状态变化时间、文件类型和链接数，并检查目录身份与入口。只看目录时间会漏掉原地覆盖，只看已知路径会漏掉新增文件。按路径读取仍要检查打开对象和最终名称。
4. 根重绑、目录拓扑不明、事件溢出、超过单批 4,096 个事件、监听丢失或证据过期时放弃局部假设。锁冲突、未决发布、文件不稳定或业务校验失败时可能直接返回错误。恢复之前不能把失败结果安装成新基线。

服务安排约 30 秒一次的完整核对，实际执行受主循环调度影响。内存映射写入、树外硬链接、远程文件系统和挂载替换都可能突破通知假设。需要立即核实时使用完整读取，组合视图可用 TUI 的 `:reload` 主动丢弃基线。

## 进程重启与缓存损坏

[解析缓存](../crates/vault/src/cache.rs)将类型化标题和元数据保存在 `~/.mcbtodo/cache/parsed/documents.bin`，增量覆盖保存在 `changes.bin`。密钥在 `~/.mcbtodo/state/parse-cache.key`。文件有认证但内容可读。缓存不能提供写权限或独立的源修订。

启动后从真实文件清单、路径和正文计算指纹，再核对缓存格式、软件包版本、根路径、可选库身份和时区。先校验缓存完整性，再解码命中项。未命中或数据损坏就重新解析，仍需核对引用和依赖环。解析规则、字段解释或编码变化时更新 `FORMAT`，即便包版本暂时不变。

[持久变更记录](../crates/vault/src/session/record.rs)仅用于 Linux 测试。日志链可以查出重排、缺口和截断，但无法发现从未登记的其他文件，因此不会凭日志跳过重启核对。

## 故障注入和重启

```sh
cargo test --locked -p mcbtodo-vault --test session --test watch
cargo test --locked -p mcbtodo-vault --lib session::recovery
cargo test --locked -p mcbtodo-vault --lib session::experiments::lost_events_and_audit
```

回归时同时比较一次独立完整读取，覆盖相同 mtime 的覆盖写、原子替换、改名、目录重绑和重启。缓存命中后仍应拒绝坏引用。查看[分阶段测量](vault-stages.md)、[重启实验](recovery-daily.md)和[捕获策略原始对照](archive/vault-capture.md)。

<a name="这次修改的具体路径"></a><a name="实验方法"></a><a name="单文件写入总耗时"></a><a name="一次写入的阶段"></a>
<a name="服务端到客户端"></a><a name="本轮提出的下一步"></a><a name="复测"></a>

[按原章节标题查阅历史全文](archive/vault-capture.md) · [工程历史目录](archive/README.md)
