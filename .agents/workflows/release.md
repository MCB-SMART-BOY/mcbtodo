# 发布准备

确认版本、目标平台、源码提交和许可证。按[贡献流程](contribution.md)核对第三方来源与通知，检查标签对应的源码、样例、夹具和归档不含个人数据。核对核心与 SDK 示例的锁文件从 crates.io 解析已发布的 Meros 模块，运行依赖边界测试。CI 和独立解包构建均不得依赖其他仓库的本地检出或补丁。

发行说明列出破坏性变更、实际可读输入、切换条件、恢复与尚未覆盖的场景。试验结果与设计目标另列。若新增持久格式，须用发行产物验证一次性转换与拒绝路径。

1. 从干净、准确的发行检出运行 `cargo xtask ci`。依据[发行说明](../../distro/README.md)检查包清单、必要输入、元数据、LICENSE 与通知。先用 `cargo package --workspace --locked --exclude mcbtodo-xtask` 生成并解包编译，再用 `cargo xtask verify-crate-packages` 核对每份归档的提交、路径、干净状态、清单和许可。
2. Linux 上运行 `cargo xtask release-check --sandbox`，核对解包后的核心程序、架构、systemd 单元、校验和及实际运行结果。按需执行 `cargo xtask source-archive`。记录源码包所用的准确标签。
3. 用 `cargo xtask publish-plan` 查看 Cargo 依赖顺序。中途核对可用 `cargo xtask publish-plan --from NAME`。排除仓库自用的 xtask。预演时注明哪些依赖尚未公开。
4. 在 Linux 的 x86_64 和 aarch64 上分别运行 `cargo xtask linux-dist --out-dir target/dist`。检查核心与 SDK 的来源清单、解包后的沙箱、独立消费程序的真实提交与回执。Windows 和 macOS 的两种架构另验 `cargo xtask portable-dist --out-dir target/dist`。在每个已有正式标签的干净检出上执行，目标目录须尚不存在。打标签前可将 `--out-dir target/dist` 改成 `--check` 预演，临时文件会在检查结束后丢弃。
5. [桌面仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 从 crates.io 精确锁定 `mcbtodo-client`，独立运行构建、测试和标签发行。按架构准备来自可信桌面发行的归档、来源清单和校验和。[组合包工作流](../../.github/workflows/suite.yml)在核心标签上接收已发布的 `desktop_tag`。本机用相同输入运行 `cargo xtask suite-dist --core-dir target/dist --desktop-dir /path/to/desktop-dist --out-dir target/suite`。检查两仓提交和标签、架构、SDK、IPC、文件清单及摘要，复验组合包、DEB 与 RPM。
6. 在解包的组合程序目录设置 `BIN`，用 `cargo xtask smoke gui --bin-dir "$BIN" --gui-binary "$BIN/mcbtodo-desktop"` 验证真实窗口。对[实际安装包](../../distro/aur/README.md#local-checks)用独立用户环境演练全新安装、旧包升级和 Cargo 切换。确认菜单指向所选桌面，CLI、Daemon、Worker 来自同一核心程序。分别核对常驻和随界面启动的服务，先退出旧服务再切换根。验证诊断能识别旧服务占用和路径冲突。核对创建、排期、完成、重启和恢复后的工作记录。区分直接启动程序、菜单启动、服务重启和整机重启的证据。

AUR 更新用 `cargo xtask aur --pin /path/to/assets`。准备两份发行源码、两种架构的组合归档、对应的核心、桌面和组合来源清单以及各自校验和。用 `cargo xtask aur` 核对两套配方，具备环境时用 `cargo xtask aur --build` 构建。另核 Nix 使用的核心源码及摘要。

使用可信旧包运行 `cargo xtask upgrade-rehearsal`，分别验证切换后零写入与已有新写入的回退。参数与操作顺序见[0.7.0 切换指南](../../docs/release-0.7.md)。

各项检查均不授予上传权限。已有明确授权时才用 `cargo publish --locked -p NAME` 发布对应包。GitHub Release、资产上传、AUR 与上游各自核对授权和最终可见结果，报告已公开版本与失败项。

版本更新后，用新构建的 CLI 向临时目录导出本仓库的固定输入，时间固定为 `2026-11-20T00:00:00Z`，时区为 UTC。命令见[投影契约](../../docs/contracts/mcbtodo-projection-v1.md)。核对字段变化，仅更新 `docs/contracts/vectors/valid/complete-snapshot/` 这一份完整样例。运行 `cargo test --locked -p mcbtodo-vault --test projection --test projection_contract`，再运行 `cargo test --locked -p mcbtodo --test projection`。禁止只替换版本字符串，快照身份包含导出器版本。
