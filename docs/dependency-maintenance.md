# 依赖维护

<a name="dependency-maintenance"></a>

开发与 CI 跟随 Rust stable。根工作区在 [Cargo.toml](../Cargo.toml) 声明当前 Rust 版本要求，[Cargo.lock](../Cargo.lock) 固定注册表依赖。本仓库还维护独立 SDK 示例的 [Cargo.lock](../examples/sdk-daily/Cargo.lock)。Meros 从 crates.io 解析。发布前核对所有内部依赖的版本，避免解包构建选中旧包。

CI 从干净检出运行 `cargo xtask crate-check`，逐包解开编译，核对实际归档中的提交和许可。按[发布检查](../.agents/workflows/release.md)复查依赖、许可证和发布顺序。

[Dependabot 配置](../.github/dependabot.yml)每周检查根 Cargo 工作区和 GitHub Actions，每类最多 10 个开放更新请求。它不会代替审查，也不能证明远端仓库已配置分支保护。[GUI](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/Cargo.toml)在独立仓库维护自己的依赖与锁文件。

反复解包同一个开发版本时，给 `cargo xtask crate-check` 提供新的 `CARGO_TARGET_DIR`。这样可避开 Cargo 临时注册表中同名同版本的旧包。更新 Meros 时，先确认所需版本已在 crates.io 公开。

## 修改根依赖

1. 先看 `cargo tree --locked -i 包名` 查明实际消费者。检查上游变更、平台要求、相关安全公告与许可。用 `cargo update -p 包名` 局部更新，并逐项审查锁文件新增、移除和多版本依赖。
2. [领域层](../crates/domain/Cargo.toml)使用零依赖的 `meros-dag 0.1.2`。只有 [meros-adapter](../crates/meros-adapter/Cargo.toml)使用 `meros 0.4.5` 和 `runtime`。底层由 `libmeros 0.1.3` 提供。根锁文件各解析一份，独立 SDK 示例只需要 DAG 工具。核对[边界测试](../xtask/tests/dependency_boundary.rs)、[集成说明](meros-integration.md)和[第三方通知](third-party-notices.md)。
3. 只更新核心时调整 `workspace.package.version` 和对应包的 registry 约束。SDK 与 domain、platform、ports、workflow、protocol 在各自清单独立声明版本。只有这些包本身变化时才相应更新它们的版本和根清单的精确构建依赖。检查根目录和 `examples/sdk-daily`、`apps/android/native`、`apps/android-owner` 四份锁文件使用同一份注册表 DAG 版本和摘要。运行 `cargo xtask check-clients` 和 `cargo xtask smoke sdk`。`xtask` 和独立 GUI 均不发布到 crates.io。
4. GitHub Action 更新保留不可变提交 SHA，审核对应的版本注释和工作流权限。涉及打包或构建工具时，按[发布工作流](../.agents/workflows/release.md)检查包内容、发行归档和解包后的实际程序。

```sh
cargo xtask verify
cargo test --locked -p mcbtodo-xtask --test dependency_boundary
cargo test --locked -p mcbtodo --test workspace_root
cargo run --locked --bin mcbtodo -- --vault tests/fixtures/vault --timezone Asia/Shanghai validate
```

<a name="desktop-gui-dependencies"></a>

## 桌面 GUI 依赖

先确认所需的 `mcbtodo-client` 版本已在 crates.io 公开。在 [mcbtodo-desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 仓库更新其精确版本和 [Cargo.lock](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/Cargo.lock)。以下命令在桌面仓库根目录运行，`cargo xtask check-sdk` 核对实际解析的包来源及唯一直接依赖的 mcbtodo 包。

```sh
cargo xtask check-sdk
cargo build --locked
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

最后连接同一工作区契约的 Daemon，按[桌面指南](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)验证日历、日程、计时、工作台、断开后的提示和重新连接。根工作区测试不会运行这套独立检查。
