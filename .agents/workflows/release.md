# 发布准备

确认版本、目标平台、源码提交和许可证。按[贡献流程](contribution.md)核对第三方来源与通知，检查标签对应的源码、样例、夹具和归档不含个人数据。核对根与 GUI 的锁文件从 crates.io 解析已发布的 Meros 模块，运行依赖边界测试。CI 和独立解包构建均不得依赖其他仓库的本地检出或补丁。

发行说明列出破坏性变更、实际可读输入、切换条件、恢复与尚未覆盖的场景。试验结果与设计目标另列。若新增持久格式，须用发行产物验证一次性转换与拒绝路径。

1. 从干净、准确的发行检出运行 `cargo xtask ci`。依据[发行说明](../../distro/README.md)检查包清单、必要输入、元数据、LICENSE 与通知。`cargo xtask verify-crate-packages` 验证待发布 crate 的发布约束。
2. Linux 上运行 `cargo xtask release-check --sandbox`，核对解包后的四个程序、架构、systemd 单元、校验和及实际运行结果。按需执行 `cargo xtask source-archive`。记录源码包所用的准确标签。
3. 用 `cargo xtask publish-plan` 查看 Cargo 依赖顺序。中途核对可用 `cargo xtask publish-plan --from NAME`。排除仓库自用的 xtask。预演时注明哪些依赖尚未公开。
4. 用 `cargo xtask aur` 检查配方，具备环境时用 `cargo xtask aur --build` 构建。核对 AUR 与 Nix 使用的准确源码资产和摘要。

各项检查均不授予上传权限。已有明确授权时才用 `cargo publish --locked -p NAME` 发布对应包。GitHub Release、资产上传、AUR 与上游各自核对授权和最终可见结果，报告已公开版本与失败项。

版本更新后，用新构建的 CLI 向临时目录导出本仓库的固定输入，时间固定为 `2026-11-20T00:00:00Z`，时区为 UTC。命令见[投影契约](../../docs/contracts/mcbtodo-projection-v1.md)。核对字段变化，仅更新 `docs/contracts/vectors/valid/complete-snapshot/` 这一份完整样例。运行 `cargo test --locked -p mcbtodo-vault --test projection --test projection_contract`，再运行 `cargo test --locked -p mcbtodo --test projection`。禁止只替换版本字符串，快照身份包含导出器版本。
