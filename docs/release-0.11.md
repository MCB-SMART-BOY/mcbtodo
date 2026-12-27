# mcbtodo 0.11.0 升级指南

**手机用户**请下载 [Android GPUI 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.12.0)。同包 GPUI 直接更新，旧原生版按[应用迁移说明](../apps/android/README.md)覆盖升级。请保留原应用及数据。手机内含本机核心，无需在手机上执行下面的电脑端命令。

**电脑用户**请配套升级核心和 Desktop。已有 SQLite 工作区要先停写，保留完整旧根和旧程序，再把副本转换到新目录。安装软件包不会转换数据。

## 版本与下载

| 用途 | 本次发行 | 选择与限制 |
| --- | --- | --- |
| 电脑工作台 | [核心 0.11.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.11.0) 与 [Desktop 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/releases/tag/v0.12.0) | Linux、macOS、Windows 均有 x86_64 与 ARM64 包。[按平台安装](../distro/README.md#按平台安装)。Arch Linux 已装两者时在同一笔事务中升级 |
| Android 工作台 | [正式 APK](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/android-v0.12.0/mcbtodo-android-0.12.0.apk) | ARM64 和 x86_64 共用一个安装包。构建请在两个仓库选 `android-v0.12.0` 标签，电脑端标签仍含早期 Android 实现 |
| 自建客户端 | [mcbtodo-client 0.12.0](https://crates.io/crates/mcbtodo-client/0.12.0) | 按[SDK 手册](client-sdk.md)选择特性，核对 IPC 与工作区契约 |
| 可选邮件来源 | [mcbmail 0.1.1](https://github.com/MCB-SMART-BOY/mcbmail/releases/tag/v0.1.1) | 通过[资源协议](vault-sources.md)接入。预编译包适用于 Linux ARM64，要求 glibc 2.38 或更新版本 |

Windows 桌面 MSI 默认附带私有核心，安装需要管理员权限，程序和安装包均未附发布者签名。macOS 应用采用临时签名，未经 Apple 公证。[两种架构的升级实测](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/actions/runs/52048584551)中均可重开，但 Gatekeeper 均拒绝通过评估。请遵循设备的系统信任策略。

开发时，本次主锁使用 [Meros 0.4.6](https://github.com/MCB-SMART-BOY/meros/releases/tag/v0.4.6)、[libmeros 0.1.3](https://github.com/MCB-SMART-BOY/libmeros/releases/tag/v0.1.3) 和 [meros-dag 0.1.2](https://github.com/MCB-SMART-BOY/meros/releases/tag/meros-dag-v0.1.2)。这些库由 Cargo 解析，安装工作台无需单独下载。

## 先核对程序

分别运行 `mcbtodo --build-info` 和 `mcbtodo-desktop --build-info`，对照下面两个字段。切换后重启实际提供服务的核心，检查[服务路径](../deploy/systemd/README.md)。

| 字段 | 必须匹配的值 |
|---|---|
| `workspace_ipc` | `12` |
| `workspace_contract` | `segments-v2.plan-set-v1.vault-v1` |

IPC 9、10 和两种 IPC 11 预览都无法与本版混用。排期预览版的契约缺少引用能力，Vault 预览版没有契约字段。请求和回复在读取业务内容之前均校验版本与契约。Worker 仍使用私有协议 v2，资料来源使用[独立资源协议 v1](vault-sources.md)，两者都不能代替工作区握手。

## 可转换的 SQLite 工作区

下表只列便于辨认的指纹前缀。程序对照[完整清单](../crates/platform/src/workspace/manifest.rs)及数据库结构，验证历史、回执、资源和业务状态。不要手动改写格式标记。

| 来源 | 指纹前缀 | 处理方式 |
|---|---|---|
| 0.3.0、0.3.1 | `e708a6fb8d19` | 仅升级完整工作区，须有配套 WAL |
| 0.4 系列至 0.9.1 | `8f189817acc4` | 个人授权格式，保留确认记录 |
| 团队与管理组预览 | `58ab9b91d6cb`、`e2111ff3b6a2`、`f952ce07274b` | 转换后核对管理者、成员和[接管路径](scope-authorization.md#旧工作区转换) |
| 0.10 系列及分段排期预览 | `85e24a9e771f` | 逐笔检查历史，即便最后只剩一段，也要核对过去的多段安排及撤销记录 |
| 私人引用和可授权的 Vault 引用预览 | `6e35463547bf`、`7098a20d2557` | 保留外库根、世代、对象和版本策略。不会向旧授权追加引用权限 |
| 本版 | `bc1700b60047` | 使用本版打开。未知格式停止处理 |

## 升级和回退

1. 用旧程序核对未决请求和已知回执。退出所有客户端，停止服务和同步。保留完整旧根、确认记录、数据库及附属文件、资源、草稿、设备配置和原程序。
2. 在 Linux、macOS 或 Windows 上用配套桌面升级，也可以按[迁移步骤](migration.md#升级旧-sqlite-工作区)运行 `mcbtodo upgrade 源根 新根`。只有受支持的备份时，先执行 `mcbtodo backup --verify 备份目录`，再用 `mcbtodo restore 备份目录 新根`。目标目录必须尚不存在。没有本机绑定且有多名管理者时，显式提供 `--manager USER_ID`。
3. 核对原根 UUID、新世代、工作及各段起止时间、计划、历史回执和附件。用 `mcbtodo --vault 新根 workspace receipt 请求ID` 查证旧决定。不要把旧请求当作新提交重发。升级或恢复会关闭旧会话并撤销普通授权。核对团队、管理者与外部来源后再重新授权。
4. 核对通过后，在桌面选择新根。Linux 上执行 `mcbtodo --vault 新根 workspace use`，检查服务启动参数并重启。保留原件。新根无后续写入时可以停用新版，恢复旧程序和原根的配对。已有新写入时须先保全两份，逐笔核对事件和外部效果。没有自动反向转换。

Markdown Vault 保持独立，参见[完成日志升级](exchange.md#离线升级-markdown-完成日志)。上述命令以 Linux 为例。Windows 仅支持本机 NTFS 卷。[PowerShell 示例](migration.md#升级旧-sqlite-工作区)列出了升级和恢复两种路径。Markdown 备份和私有提案限 Unix。Android 按[应用迁移说明](../apps/android/README.md)保留应用数据，切勿先卸载旧应用。

## 操作变化

- **排期和计划**　用 `mcbtodo week --json` 查看一周，用 `mcbtodo tui --week` 打开周视图。一项工作可有多段安排。替换或撤排要带上原起止时间。确认计划时核心会重新检查整组时段、前置关系和当前授权。预览过期时应重新读取并确认。
- **批量完成**　新增完成事件按完整依赖图的拓扑顺序筛选，逐项结果仍按首次输入顺序返回。重放保留已决定的[历史事件次序](done-batch.md)。
- **资料引用**　引用保存在发起库。查看共享引用要有本范围的 `read,citations` 和直接收录，读取目标内容还要经过来源授权。目标换代、离线或撤权时保留引用记录，不自动连接同名来源。
- **终端和 Agent**　Linux 用 `mcbtodo tui --choose` 选择工作区，`mcbtodo agents` 只列出设备程序。在[会话](agent-programs.md)中区分单次问答、ACP 工具审批和独立终端。设备偏好与私人登录不随团队库转移。
- **自建客户端**　重新编译并核对 [SDK 特性与回执处理](client-sdk.md)。提交后丢失回复要按原身份核对结果。当前看不到回执时保留未决状态，避免重复执行。
