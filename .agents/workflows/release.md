# 发布准备

确认版本、目标平台、源码提交和许可证。按[贡献流程](contribution.md)核对第三方来源与通知，检查标签对应的源码、样例、夹具和归档不含个人数据。核对核心与 SDK 示例的锁文件从 crates.io 解析已发布的 Meros 模块，运行依赖边界测试。CI 和独立解包构建均不得依赖其他仓库的本地检出或补丁。

发行说明列出破坏性变更、实际可读输入、切换条件、恢复与尚未覆盖的场景。试验结果与设计目标另列。若新增持久格式，须用发行产物验证一次性转换与拒绝路径。

1. 从干净、准确的发行检出运行 `cargo xtask ci`。依据[发行说明](../../distro/README.md)检查包清单、必要输入、元数据、LICENSE 与通知。用 `cargo xtask crate-check --publish-dry-run` 打包并解包编译，核对每份归档的提交、路径、干净状态、清单和许可，再预演发布。普通 CI 用 `cargo xtask crate-check`，省去发布预演。
2. Linux 上运行 `cargo xtask release-check --sandbox`，核对解包后的核心程序、架构、systemd 单元、校验和及实际运行结果。按需执行 `cargo xtask source-archive`。记录源码包所用的准确标签。
3. 用 `cargo xtask publish-plan` 查看 Cargo 依赖顺序。中途核对可用 `cargo xtask publish-plan --from NAME`。排除仓库自用的 xtask。预演时注明哪些依赖尚未公开。
4. 在 Linux 的 x86_64 和 aarch64 上分别运行 `cargo xtask linux-dist --out-dir target/dist`。检查核心与 SDK 的来源清单、解包后的沙箱、独立消费程序的真实提交与回执。Windows 和 macOS 的两种架构另验 `cargo xtask portable-dist --out-dir target/dist`。用 SDK 启动解包后的核心子进程，在临时目录验证 SQLite 建库、跨窗口更新与重启。Windows 样本使用本地 NTFS 卷。分别记录 SDK 行为与实际窗口验证结果。在每个已有正式标签的干净检出上执行，目标目录须尚不存在。打标签前可将 `--out-dir target/dist` 改成 `--check` 预演，临时文件会在检查结束后丢弃。
5. 桌面仓库从 crates.io 精确锁定 `mcbtodo-client`，独立运行构建、测试和标签发行。核心仓库从已发布的标签重组核心 DEB、RPM，可选配对一个桌面版本。按[打包说明](../../distro/README.md#linux-组合包)从主分支运行工作流，核对两仓提交、版本、归档、程序摘要、架构及 IPC。
6. 由[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)验证真实窗口、跨客户端观测、断线恢复和桌面发行归档。包管理器在隔离环境中验证缺失核心、工作区契约依赖、单独升级核心和桌面、卸载、重装及数据保留。检查服务单元、菜单、图标的文件归属，区分安装验证和真实登录、重启验证。

[Arch 核心配方](../../distro/aur/README.md)只使用核心源码和两个架构的核心发行归档、来源清单与校验和。桌面配方由桌面仓库独立生成。另核 Nix 使用的核心源码及摘要。

使用可信的单程序旧版运行 `cargo xtask replay --baseline /path/to/old/mcbtodo`，[对照日常响应、重启和投影](../../docs/engineering.md#重构期间必须保住的行为)。另用可信旧包运行 `cargo xtask upgrade-rehearsal`，分别验证切换后零写入与已有新写入的回退。参数与操作顺序见[0.7.0 切换指南](../../docs/release-0.7.md)。

## 历史写入器与当前候选

输入限于已核验来源和摘要的本机程序。使用全新的临时 HOME 和合成数据，记录每次输出的写入器及读取器摘要。以下命令的 `--baseline` 可重复传入。请为每种历史契约选择相应版本，逐项报告不能生成的对象或备份。

- 对 SQLite 用 `cargo +stable xtask upgrade-history --baseline OLD --candidate NEW`。检查原件摘要、根与世代、旧回执、依赖解锁、新备份再次恢复和拒绝覆盖。支持分段的预览写入器另加 `--segments`，核对已缩回单段的历史。0.3 和旧 Windows 写入器保留完整原目录，其他有 SQLite 备份能力的版本还需核对旧备份直接恢复。
- 在 macOS 和 Windows 的原生 CI 与归档核验中，`MCBTODO_PREVIOUS_CORE=v0.10.1` 让同一套检查使用对应架构的旧发行附件。解包前校验仓内登记的 SHA-256。使用该旧程序分别生成 CLI 与 SDK 的临时来源，核对冷备份、名册和接管。旧 Windows CLI 只能准备本机所有者，Unix 上额外建立普通授权和会话。默认本地构建不下载或执行旧程序。Windows 在本机 NTFS 卷操作。
- Linux 上用 `cargo +stable xtask markdown-history --baseline OLD --candidate NEW` 核对文档、工作流、完成日志、备份和恢复。支持日常命令的版本再加 `--daily`。分体版的同版 `mcbtodo-daemon` 必须与 CLI 放在同一目录。为 Unix 套接字保留足够的路径长度。旧备份不会包含当时未归档的个人状态，操作前保留完整旧 HOME。

各项检查均不授予上传权限。已有明确授权时才用 `cargo publish --locked -p NAME` 发布对应包。GitHub Release、资产上传、AUR 与上游各自核对授权和最终可见结果，报告已公开版本与失败项。

版本更新后，用新构建的 CLI 向临时目录导出本仓库的固定输入，时间固定为 `2026-11-20T00:00:00Z`，时区为 UTC。命令见[投影契约](../../docs/contracts/mcbtodo-projection-v1.md)。核对字段变化，仅更新 `docs/contracts/vectors/valid/complete-snapshot/` 这一份完整样例。运行 `cargo test --locked -p mcbtodo-vault --test projection --test projection_contract`，再运行 `cargo test --locked -p mcbtodo --test projection`。禁止只替换版本字符串，快照身份包含导出器版本。
