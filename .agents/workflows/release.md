# 发布准备

两仓完整发布使用[发行工作流](../../docs/ship.md)。`cargo xtask ship plan` 查看版本和提交，`audit` 读取公开原件。仅在获准发布该组合后执行 `publish`。下面列出单项检查与手工核对路径。

确认版本、目标平台、源码提交和许可证。按[贡献流程](contribution.md)核对第三方来源与通知，检查标签对应的源码、样例、夹具和归档不含个人数据。开发 CI 与正式发行都从 crates.io 解析 Meros，按[依赖维护](../../docs/dependency-maintenance.md)核对声明、实际锁定来源和压缩包摘要。单仓解包构建必须能独立完成。

发行说明列出破坏性变更、实际可读输入、切换条件、恢复与尚未覆盖的场景。试验结果与设计目标另列。持久格式变更须用发行产物验证当前格式的读写、恢复及对未知格式的拒绝。

1. 从干净、准确的发行检出运行 `cargo xtask ci`。依据[发行说明](../../distro/README.md)检查包清单、必要输入、元数据、LICENSE 与通知。用 `cargo xtask crate-check --publish-dry-run` 打包并解包编译，核对每份归档的提交、路径、干净状态、清单和许可，再预演发布。普通分支和 PR 走开发检查。手动或版本标签触发的 Linux CI 另执行 `cargo xtask crate-check`。
2. Linux 上运行 `cargo xtask release-check --sandbox`，核对解包后的核心程序、架构、systemd 单元、校验和及实际运行结果。按需执行 `cargo xtask source-archive`。记录源码包所用的准确标签。
3. 用 `cargo xtask publish-plan` 查看 Cargo 依赖顺序。中途核对可用 `cargo xtask publish-plan --from NAME`。排除仓库自用的 xtask。预演时注明哪些依赖尚未公开。
4. 在 Linux 的 x86_64 和 aarch64 上分别运行 `cargo xtask linux-dist --out-dir target/dist`。检查核心与 SDK 的来源清单、解包后的沙箱、独立消费程序的真实提交与回执。Windows 的 x86_64 和 aarch64 原生环境另验 `cargo xtask portable-dist --out-dir target/dist`。用 SDK 启动解包后的核心子进程，在临时目录验证 SQLite 建库、跨窗口更新与重启。Windows 样本使用本地 NTFS 卷。核对两类系统各有两种架构，每种组合只有一份匹配的程序归档和来源记录。分别记录 SDK 行为与实际窗口验证结果。在待发布标签的干净检出上执行，目标目录须尚不存在。打标签前可将 `--out-dir target/dist` 改成 `--check` 预演，临时文件会在检查结束后丢弃。
5. 桌面仓库从 crates.io 精确锁定 `mcbtodo-client`，独立运行构建、测试和标签发行。核心仓库从已发布的标签重组核心 DEB、RPM，可选配对一个桌面版本。按[打包说明](../../distro/README.md#linux-组合包)从主分支运行工作流，核对两仓提交、版本、归档、程序摘要、架构及 IPC。
6. 由[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)验证真实窗口、跨客户端观测、断线恢复和桌面发行归档。包管理器在隔离环境中验证缺失核心、工作区契约依赖、单独升级核心和桌面、卸载、重装及数据保留。检查服务单元、菜单、图标的文件归属，区分安装验证和真实登录、重启验证。

[Arch 核心配方](../../distro/aur/README.md)只使用核心源码和两个架构的核心发行归档、来源清单与校验和。桌面配方由桌面仓库独立生成。另核 Nix 使用的核心源码及摘要。

## 当前核心的恢复验收

原生 CI 和解包验收使用本次构建的核心，在临时 HOME 创建 SQLite 工作区。核对备份试恢复、根身份、新世代、回执、依赖解锁、已有目标保护和未知格式拒绝。Linux 的 `cargo xtask release-check --sandbox` 与 `cargo xtask linux-dist` 还在临时目录检查初装冲突、用户单元保护、服务重启和卸载后的数据保留。离线核对 systemd 单元后直接启动受测进程，不操作登录会话的服务管理器。

按需用 `cargo xtask replay --baseline /path/to/baseline/mcbtodo` [对照日常响应、重启和投影](../../docs/engineering.md#重构期间必须保住的行为)。历史版本的验收方法见对应标签。当前发行无需下载或执行旧包。

各项检查均不授予上传权限。已有明确授权时才用 `cargo publish --locked -p NAME` 发布对应包。GitHub Release、资产上传、AUR 与上游各自核对授权和最终可见结果，报告已公开版本与失败项。

版本更新后，用新构建的 CLI 向临时目录导出本仓库的固定输入，时间固定为 `2026-11-20T00:00:00Z`，时区为 UTC。命令见[投影契约](../../docs/contracts/mcbtodo-projection-v1.md)。核对字段变化，仅更新 `docs/contracts/vectors/valid/complete-snapshot/` 这一份完整样例。运行 `cargo test --locked -p mcbtodo-vault --test projection --test projection_contract`，再运行 `cargo test --locked -p mcbtodo --test projection`。禁止只替换版本字符串，快照身份包含导出器版本。
