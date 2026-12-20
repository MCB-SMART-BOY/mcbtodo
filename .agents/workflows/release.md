# 发布准备

确认版本、目标平台、源码提交和许可证。按[贡献流程](contribution.md)核对第三方来源与通知，检查标签对应的源码、样例、夹具和归档不含个人数据。核对根与 GUI 的锁文件从 crates.io 解析已发布的 Meros 模块，运行依赖边界测试。CI 和独立解包构建均不得依赖其他仓库的本地检出或补丁。

发行说明列出破坏性变更、实际可读输入、切换条件、恢复与尚未覆盖的场景。试验结果与设计目标另列。若新增持久格式，须用发行产物验证一次性转换与拒绝路径。

1. 从干净、准确的发行检出运行 `cargo xtask ci`。依据[发行说明](../../distro/README.md)检查包清单、必要输入、元数据、LICENSE 与通知。先用 `cargo package --workspace --locked --exclude mcbtodo-xtask` 生成并解包编译，再用 `cargo xtask verify-crate-packages` 核对每份归档的提交、路径、干净状态、清单和许可。
2. Linux 上运行 `cargo xtask release-check --sandbox`，核对解包后的核心程序、架构、systemd 单元、校验和及实际运行结果。按需执行 `cargo xtask source-archive`。记录源码包所用的准确标签。
3. 用 `cargo xtask publish-plan` 查看 Cargo 依赖顺序。中途核对可用 `cargo xtask publish-plan --from NAME`。排除仓库自用的 xtask。预演时注明哪些依赖尚未公开。
4. 在两种 Linux 架构验证桌面归档、DEB 与 RPM，在两种 Windows 和 macOS 架构验证离线终端归档。核对归档内的真实机器类型、程序版本和示例。用 `cargo xtask aur --pin /path/to/assets` 从发行源码、两份组合归档和各自摘要生成两套配方，运行 `cargo xtask aur` 检查，具备环境时用 `cargo xtask aur --build` 构建。核对 AUR 与 Nix 使用的准确源码资产和摘要。
5. Linux 桌面发行先运行 `cargo xtask smoke gui`。再对[实际安装包](../../distro/aur/README.md#local-checks)用独立用户环境演练全新安装、旧包升级和 Cargo 切换。确认菜单、CLI、Daemon、Worker 来自同一次构建。分别核对常驻和随界面启动的服务，先退出旧服务再切换根。验证诊断能识别旧服务占用和路径冲突。核对创建、排期、完成、重启和恢复后的工作记录。区分直接启动程序、菜单启动、服务重启和整机重启的证据。

干净提交可用 `cargo xtask linux-dist --check` 或 `cargo xtask portable-dist --check` 预演。正式发行在干净版本标签上将 `--check` 改成 `--out-dir target/release-assets`，目标目录须尚不存在。核对来源清单中的提交、标签、平台、程序与各归档的摘要。Linux 自动导出并解压桌面源码，独立构建 `mcbtodo-desktop`。复核解包后 SDK 消费者的真实提交与回执，核对独立 GUI 文件归属和兼容清单。使用可信旧包运行 `cargo xtask upgrade-rehearsal`，分别验证切换后零写入与已有新写入的回退。参数与操作顺序见[0.7.0 切换指南](../../docs/release-0.7.md)。

各项检查均不授予上传权限。已有明确授权时才用 `cargo publish --locked -p NAME` 发布对应包。GitHub Release、资产上传、AUR 与上游各自核对授权和最终可见结果，报告已公开版本与失败项。

版本更新后，用新构建的 CLI 向临时目录导出本仓库的固定输入，时间固定为 `2026-11-20T00:00:00Z`，时区为 UTC。命令见[投影契约](../../docs/contracts/mcbtodo-projection-v1.md)。核对字段变化，仅更新 `docs/contracts/vectors/valid/complete-snapshot/` 这一份完整样例。运行 `cargo test --locked -p mcbtodo-vault --test projection --test projection_contract`，再运行 `cargo test --locked -p mcbtodo --test projection`。禁止只替换版本字符串，快照身份包含导出器版本。
