# 依赖维护

<a name="dependency-maintenance"></a>

开发与 CI 使用最新 stable Rust。从[本仓库](../CONTRIBUTING.md#在本地运行)的 [Cargo.toml](../Cargo.toml) 和 [Cargo.lock](../Cargo.lock) 解析公开依赖。当前锁定 `meros 0.5.0`、`meros-dag 0.2.0` 和 `libmeros 0.2.0`。使用 `cargo metadata --locked --all-features --format-version 1` 核对完整图与 `source`。相邻仓库的修改不会进入这份构建。

普通 Linux [CI](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/.github/workflows/ci.yml)运行 `cargo xtask ci` 和 `cargo xtask check-clients`。手动或版本标签触发的 Linux CI 另做打包与发行检查。[发布准备](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/.github/workflows/release-preparation.yml)保留解包编译、独立 Nix 发行输入检查和发布预演。

[Dependabot 配置](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/.github/dependabot.yml)每周检查根 Cargo 工作区和 GitHub Actions，每类最多 10 个开放更新请求。它不会代替审查，也不能证明远端仓库已配置分支保护。[GUI](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/Cargo.toml)在独立仓库维护自己的依赖与锁文件。

## 准备发行

用干净检出对照公开的 .crate 文件、锁文件中的 crates.io 来源和 SHA-256。根工作区、`apps/android/native`、`apps/android-owner`、`examples/sdk-daily` 与 `xtask/src/android_device/ime-fixture` 各有锁文件，在各项目运行完整的 `cargo metadata --locked --all-features --format-version 1`。每份图只检查实际用到的包，缺失、重复或混合来源时先核实清单和锁。按[发布检查](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/.agents/workflows/release.md)验证通知、解包和发布顺序。[Nix 配方](../distro/nix/README.md)也只接收单仓发行源码。重复验证同名同版本候选时给 `cargo xtask crate-check` 新的 `CARGO_TARGET_DIR`。

本次发布核心 0.12.4 的 15 个包和 SDK 0.17.0，其中三个新包分别适配 OpenCode、Pi 和 OMP。`mcbtodo-domain`、`mcbtodo-workflow`、`mcbtodo-ports`、`mcbtodo-platform`、`mcbtodo-protocol` 继续用已公开的 0.12.0。整仓检查会在本地重打这些基础包，归档摘要随提交变化。用新的临时目录再单独预演 16 个待发包，解包核对它们的 `Cargo.lock` 中五个基础包的实际来源与公开摘要。以下命令在仓库根目录执行，不上传。

```sh
(
  set -eu
  export CARGO_TARGET_DIR="$(mktemp -d)"
  test -n "$CARGO_TARGET_DIR"
  set -- --workspace --locked --exclude mcbtodo-xtask \
    --exclude mcbtodo-domain --exclude mcbtodo-workflow --exclude mcbtodo-ports \
    --exclude mcbtodo-platform --exclude mcbtodo-protocol
  cargo package "$@"
  cargo publish --dry-run --no-verify "$@"
  printf '已解包编译的候选件保存在 %s/package\n' "$CARGO_TARGET_DIR"
)
```

## 修改根依赖

1. 先看 `cargo tree --locked -i 包名` 查明实际消费者。检查上游变更、平台要求、相关安全公告与许可。用 `cargo update -p 包名` 局部更新，并逐项审查锁文件新增、移除和多版本依赖。
2. [领域层](../crates/domain/Cargo.toml)使用独立的 `meros-dag`。只有 [meros-adapter](../crates/meros-adapter/Cargo.toml)使用 `meros` 和 `runtime`。底层由 `libmeros` 提供。根锁文件各解析一份，独立 SDK 示例只需要 DAG 工具。核对[边界测试](../xtask/tests/dependency_boundary.rs)、[集成说明](meros-integration.md)和[第三方通知](third-party-notices.md)。
3. 只更新核心时调整 `workspace.package.version` 和对应包的 registry 约束。SDK 与 domain、platform、ports、workflow、protocol 在各自清单独立声明版本。只有这些包本身变化时才相应更新它们的版本和根清单的精确构建依赖。检查根目录和 `examples/sdk-daily`、`apps/android/native`、`apps/android-owner` 四份锁解析到同一份 DAG 源码。`xtask/src/android_device/ime-fixture` 另有独立锁，完整解析时也要检查。运行 `cargo xtask check-clients` 和 `cargo xtask smoke sdk`。`xtask` 仅供仓库内使用。图形客户端由 [Desktop 仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop)独立管理，包名、公开版本和安装方式以该仓库的清单与实际发行记录为准。
4. GitHub Action 更新保留不可变提交 SHA，审核对应的版本注释和工作流权限。涉及打包或构建工具时，按[发布工作流](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.4/.agents/workflows/release.md)检查包内容、发行归档和解包后的实际程序。

请从[独立开发终端](engineering.md#从故障选入口)运行以下本地验证，避免测试服务继承其他工作区的票据或过长的临时路径。

```sh
cargo xtask verify
cargo test --locked -p mcbtodo-xtask --test dependency_boundary
cargo test --locked -p mcbtodo --test workspace_root
cargo run --locked --bin mcbtodo -- --vault tests/fixtures/vault --timezone Asia/Shanghai validate
```

<a name="desktop-gui-dependencies"></a>

## 桌面 GUI 依赖

[mcbtodo-desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 的正式清单锁定已发布的 SDK，桌面有自己的锁文件。在桌面仓库根目录用 `cargo +stable xtask check-sdk` 核对注册表来源。`cargo +stable test --locked` 和 `cargo +stable clippy --locked --all-targets -- -D warnings` 也沿用这份清单。

想在发布前确认**当前检出的 SDK** 能否连接配套核心，可在 Linux 上用 Bash 和 jq 检查。先装好[桌面构建依赖](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/.github/workflows/ci.yml)，将两个完整仓库并排放在同一父目录，桌面目录命名为 `mcbtodo-desktop`。在核心仓库根目录执行。设置 `CARGO_TARGET_DIR` 时建议给出绝对路径。

```bash
(
  set -euo pipefail
  sdk="$PWD/crates/client"
  core=$(cargo +stable build --locked -p mcbtodo --bin mcbtodo --message-format=json-render-diagnostics |
    jq -er 'select(.reason=="compiler-artifact" and .target.name=="mcbtodo" and .executable!=null) | .executable')
  test -x "$core"
  cd ../mcbtodo-desktop
  desktop=$(cargo +stable xtask local-sdk "$sdk")
  test -x "$desktop"
  cargo +stable xtask check-pair "$sdk" "$desktop" "$core"
)
```

`local-sdk` 只在临时副本替换依赖并核实实际编入的 SDK。想连同常规测试一起跑，可在桌面仓库另行执行 `cargo +stable xtask local-sdk ../mcbtodo/crates/client --test`，此时标准输出还包含测试结果，不要将整段输出当程序路径。详见[桌面联调](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/xtask.md#本地-sdk-联调)。

`check-pair` 检查两端的 `workspace_ipc` 和 `workspace_contract`。本版预期 IPC 13。版本不匹配时先核对两个检出和实际输出路径，不要只改锁中版本。此步不能证明外部传入的程序来源。最后按[桌面指南](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)在演练库验证日历、日程、计时、工作台、断开后的提示和重新连接。根工作区测试不会运行这套独立检查。
