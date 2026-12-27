# 依赖维护

<a name="dependency-maintenance"></a>

开发与 CI 跟随 Rust stable。按[开发指南](../CONTRIBUTING.md#在本地运行)并排检出源码。根 [Cargo.toml](../Cargo.toml) 同时声明外部路径和版本。路径包在 [Cargo.lock](../Cargo.lock) 中没有注册表来源或校验和，锁文件也不记录相邻仓库的提交。使用 `cargo metadata --locked --all-features --format-version 1` 核对实际来源，记录每个检出的提交和工作树状态。CI 配对提交见[检出步骤](../.github/actions/checkout-meros/action.yml)。

普通 Linux [CI](../.github/workflows/ci.yml)运行 `cargo xtask ci` 和 `cargo xtask check-clients`。手动或版本标签触发的 Linux CI 另做打包与发行检查。[发布准备](../.github/workflows/release-preparation.yml)保留解包编译、独立 Nix 发行输入检查和发布预演。

[Dependabot 配置](../.github/dependabot.yml)每周检查根 Cargo 工作区和 GitHub Actions，每类最多 10 个开放更新请求。它不会代替审查，也不能证明远端仓库已配置分支保护。[GUI](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/Cargo.toml)在独立仓库维护自己的依赖与锁文件。

## 准备发行

按依赖顺序核实 libmeros、meros-dag 和 Meros 已发布。发行检出须将跨仓依赖改为对应的 crates.io 版本，重新解析各份锁，核对来源、唯一版本和校验和，并将开发期检查同级路径的边界测试同步切换为验证注册表来源。先用完整的 `--locked` 解析验证，再按[发布检查](../.agents/workflows/release.md)复查许可、通知、解包和发布顺序。单独源码包和 [Nix](../distro/nix/README.md) 收不到相邻仓的源码。反复运行 `cargo xtask crate-check` 时使用新的 `CARGO_TARGET_DIR`，避免复用同名同版本旧包。

## 修改根依赖

1. 先看 `cargo tree --locked -i 包名` 查明实际消费者。检查上游变更、平台要求、相关安全公告与许可。用 `cargo update -p 包名` 局部更新，并逐项审查锁文件新增、移除和多版本依赖。
2. [领域层](../crates/domain/Cargo.toml)使用独立的 `meros-dag`。只有 [meros-adapter](../crates/meros-adapter/Cargo.toml)使用 `meros` 和 `runtime`。底层由 `libmeros` 提供。根锁文件各解析一份，独立 SDK 示例只需要 DAG 工具。核对[边界测试](../xtask/tests/dependency_boundary.rs)、[集成说明](meros-integration.md)和[第三方通知](third-party-notices.md)。
3. 只更新核心时调整 `workspace.package.version` 和对应包的 registry 约束。SDK 与 domain、platform、ports、workflow、protocol 在各自清单独立声明版本。只有这些包本身变化时才相应更新它们的版本和根清单的精确构建依赖。检查根目录和 `examples/sdk-daily`、`apps/android/native`、`apps/android-owner` 四份锁解析到同一份 DAG 源码。`xtask/src/android_device/ime-fixture` 另有独立锁，完整解析时也要检查。运行 `cargo xtask check-clients` 和 `cargo xtask smoke sdk`。`xtask` 和独立 GUI 均不发布到 crates.io。
4. GitHub Action 更新保留不可变提交 SHA，审核对应的版本注释和工作流权限。涉及打包或构建工具时，按[发布工作流](../.agents/workflows/release.md)检查包内容、发行归档和解包后的实际程序。

```sh
cargo xtask verify
cargo test --locked -p mcbtodo-xtask --test dependency_boundary
cargo test --locked -p mcbtodo --test workspace_root
cargo run --locked --bin mcbtodo -- --vault tests/fixtures/vault --timezone Asia/Shanghai validate
```

<a name="desktop-gui-dependencies"></a>

## 桌面 GUI 依赖

[mcbtodo-desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 的开发清单使用同级核心中的 SDK，保留独立锁文件。先在核心仓库运行 `cargo build --locked -p mcbtodo`。以下命令在桌面根目录运行，假设两仓都使用默认 target 路径。正式发行前把 SDK 依赖切换到已发布的精确版本，更新锁并执行 `cargo xtask check-sdk`。该检查应拒绝开发路径。

```sh
cargo build --locked
cargo xtask check-pair ../mcbtodo/crates/client target/debug/mcbtodo-desktop ../mcbtodo/target/debug/mcbtodo
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

最后连接同一工作区契约的 Daemon，按[桌面指南](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)验证日历、日程、计时、工作台、断开后的提示和重新连接。根工作区测试不会运行这套独立检查。
