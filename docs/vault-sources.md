# 资料来源与长期跨 Vault 关系

工作区使用 [IPC 13](release-0.12.md)，资料来源独立使用资源协议 v1。请核对核心和客户端 `--build-info` 的 `workspace_ipc` 与 `workspace_contract`。在 Linux 上按下文配置本地来源。

## 先决定是否进入会话

- 要核对一封邮件，在资料页按 `Q` 或对私人摘录发起单次正文问答。先明确改用受限连接。工具关闭，发送前后都会核对授权，结果不写入会话。若权限变化，回到来源确认。
- 要在项目里继续工作，按[本机项目操作](agent-programs.md#以本人身份在项目里提问)选择目录和接收方，手工附上材料并检查。这里会保留会话，程序可能依照自身权限使用工具。撤销资料授权无法收回此前已经发送的文本。

## 谁拥有哪条事实

发起库提交“这个工作或范围引用了那个对象”。来源库决定对象此刻是否可读、能读哪个表示。在资料页使用 `Q` 或对私人摘录做单次问答时，受限程序得到经确认的提问和所选纯文本。普通项目会话另受本机程序和账号原有权限影响。没有跨系统事务，消息同步、标签、删除及发信仍归来源处理。程序没有外部消息表、处理决定表、通用外部对象表或只读 Vault 子类。

`RelationKind::Cites` 复用普通关系的 ID、归属、修订与历史。`source` 指向本库工作或范围，`target` 与 `binding {vault, epoch, kind, pin}` 共同确定目标。目标与本库工作同 UUID 也不会成为本地硬依赖。SQLite 的 `citations` 是这种边的存储表，主键仍是关系 ID，外库目标没有本地外键。引用跟随本地来源的归属变化，不会增加成员、传播权限或改变计划。

| 事件 | 持久事实 | 再次打开 |
|---|---|---|
| 正文或对象变化 | 原关系不变 | 原生对象允许同世代跟随。固定版本只在指纹一致时读当前表示 |
| 来源离线、撤权、查询缺失、预算不足 | 保留原边 | 报告不可用或未查全，不能推断删除、完成或待办归零 |
| 同根恢复、换根、配置丢失 | 保留原边 | 拒绝自动接续。重新选择、核对后显式替换 |
| 更换目标或版本 | 同一事务撤销旧边、创建新 ID | 失败整体回滚。旧关系保留在提交历史 |
| 解除关联 | 退役本地关系 | 不修改来源对象，不删除历史或撤回已发送的文本 |

`pin` 必须显式提供。原生 `null` 表示同一根和世代内跟随，固定版用 64 位小写十六进制 SHA-256 指纹。资源核对修订、媒体类型及所读文本，邮件还核对目标与主题。工作和范围核对版本化的对象表示。指纹不能恢复旧正文，也不证明原文在某时已交付。确需保留证据时，另行决定保存摘录的范围、权限与期限。

创建和更换通过管理接口提交，以预览时的工作区游标为基准。不能用普通工作编辑 `workspace apply` 批次提交 `cite`。新边仅对管理者可见。管理者可将一条边直接收录到它所属的 Scope。普通成员需要该范围上有效的 `read,citations`，且边的 home 和直接收录必须同在此范围。单独分享工作、添加成员或授予 notes 均不公开边。取消收录、撤权、退出授权组都会影响下一次查询。转移来源工作时应先从原范围和目标范围撤收，迁移后重新明确选择共享。历史与其他管理员仍可能包含端点。私人整理请使用个人 Vault。

## 授权与路由

当前工作区会话决定可见哪些关系。目标服务对自己的目录、正文、引用和 Agent 请求分别鉴权。持票者可读取的内容始终可能被抄录。用途权限约束遵循协议的操作，不能防止另存。撤权也不能收回已发送的输入。

Linux 本机直连管理者使用 `~/.config/mcbtodo/sources.toml`。票据会话或远端工作区使用同一目录的 `sources.<root>.<epoch>.<user>.toml`，三段 UUID 来自当前工作区。没有成员配置时仅列当前工作区。目录 0700，配置和票据 0600，票据使用绝对路径。

```toml
[[source]]
name = "展览来信"
ticket = "/absolute/private/reader.ticket"
```

服务地址、信任锚、预期 Vault、代次和单独授权由票据携带。更名、调整顺序、不同成员分别领票不会改变引用。旧设备的 provider 配置与本地身份记录不能直接升级。显示名、Message-ID 和同名账户均不足以认定同源。保留老记录以供人工核对，打开新来源后显式替换原关系。请勿把票据、路径、上游密码或原信放进共享工作区。

## 自有服务示例

安装支持资源协议 v1 的 mcbmail 后，在全新目录中运行。此命令组使用本机回环服务与示例信件。实际跨设备连接需要配置可到达的具体 IP，安全交付每人自己的票据。不同权限可通过不同 grant 绑定。

```bash
umask 077
trial=$(mktemp -d)
mcbmail --dir "$trial/mail" init --listen 127.0.0.1:7841
printf 'Subject: Example\r\n\r\nOne message.\r\n' | mcbmail --dir "$trial/mail" deliver
mcbmail --dir "$trial/mail" grant --subject me --text --cite --agent --out "$trial/reader.ticket"
printf '%s\n' "$trial/reader.ticket"
mcbmail --dir "$trial/mail" serve
```

将打印的票据绝对路径填入独立测试 HOME 的来源配置。mcbmail 接收和保存邮件，客户端无需安装归档服务、提供商适配器或邮件解析库。使用其他实现时只要遵循相同的资源协议即可。当前主工作区的提交、回执和授权图仍通过原生协议处理。

## 客户端与服务契约

1. SDK 启用 `vault-service`，通过 `Service::connect` 或 `Desk::sources` 和 `Source::open` 连接。所有配置来源使用[独立资源协议 v1](../crates/protocol/src/vault.rs)。每次请求建立一条 TLS 连接，以票据中的 CA 和 IP 校验服务器，帧长使用四字节大端整数，JSON 请求上限 4096 字节，回复上限 8 MiB。服务匹配版本、根、代次、授权、到期与资源范围。每次重新打开或用作 Agent 输入都复核。
2. `Vault::identity` 返回来源身份，`operations` 发现可用操作。按 `catalog`、`text` 分别判断，分页检查 next 与 omitted。服务 v1 提供资源读取，日常写入及回执能力显示为 Unsupported。原生会话继续按权限提供写入。缺少某项授权与实现不支持该操作含义不同。
3. 选择资源后 `read_text`，确认时 `pinned` 再按引用用途取回同一表示。通过 `ResourceEdit::Cite` 创建或替换，`ResourceEdit::Unlink` 撤销。重开后用 `Address::from_relation`、`Vault::resolve` 核对。跨库 WorkItem 和 Scope 可由原生 SDK 构造并由支持的服务解析。
4. 单次问答需要另启用 `native-agent`。展示 `Desk::review_for_agent` 返回的真实正文与目的地，由用户确认 `ask`。SDK 在实际调用前复查来源授权、文字及工作区策略。禁止工具、直接提交和线程续用。提问与材料编码后合计上限 64 KiB。邮件内容可能包含误导性指令。

## 升级与复验

IPC 13 无法与 IPC 12 或更早的客户端混用。0.11.0 的正常 SQLite 工作区无需转换，更早格式请查[升级指南](release-0.12.md#升级和回退)。原有私有引用契约可导入，不会向旧授权增加 citations。恢复或正式升级到新的工作区世代会关闭旧会话、撤销普通授权。旧边仍指向原世代，不按显示名重连。

在完整检出的核心仓库根目录用 Linux Bash、jq 和 Rust stable，按本机默认目标构建。以下只在测试子进程中指定本次构建的程序目录、清除会话和库选择变量，并选用短临时路径。`native_citation` 会启动两个临时工作区，不需要私人信件。

```bash
(
  set -euo pipefail
  unset MCB_SESSION MCB_VAULT
  export TMPDIR=/tmp
  bin=$(cargo +stable metadata --locked --no-deps --format-version 1 |
    jq -er '.target_directory + "/debug"')
  cargo +stable build --locked -p mcbtodo --bin mcbtodo
  test -x "$bin/mcbtodo"
  export MCB_RUNTIME_DIR="$bin"
  cargo +stable test --locked -p mcbtodo-client --all-features
  cargo +stable test --locked -p mcbtodo-client --all-features --test native_citation -- --ignored
)
```

确认最后一条确实执行了测试。若提示缺少核心，先核对构建输出、程序路径和执行权限，不要换成 PATH 里的其他版本。

`service_citation` 测试需要两张指向同一组专用合成信件的票据，分别设置 `MCB_VAULT_TICKET`（含 text、cite、agent）和 `MCB_READ_TICKET`（仅 text）。两封信中最新一封须含 three room labels。测试不写入真实邮箱，默认使用隔离回显进程。
