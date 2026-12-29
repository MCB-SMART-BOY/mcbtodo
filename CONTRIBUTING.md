# 参与 mcbtodo 开发

以下步骤需要完整 Git 检出。构建源码包不含仓库协作配置、外部测试样本或完整验收记录。线上链接便于查阅发行时的依据，开发时按当前检出的 `.agents/` 和 `.github/` 执行。

从一个能复现的用户场景开始。先读[使用说明](README.md)和[当前架构](docs/architecture.md)，再对照[设计目标](docs/design.md)。改动范围、验证方法、未覆盖风险应当能在一次评审里说明清楚。

## 单独开发桌面

[mcbtodo-desktop](https://github.com/MCB-SMART-BOY/mcbtodo-desktop) 独立构建。正式版锁定公开 SDK。只有联调本地改动时，才将桌面或[测试应用](docs/client-sdk.md)与 `mcbtodo` 两个检出放在同一父目录，在隔离分支指向 `../mcbtodo/crates/client`。按桌面仓库的说明复核 Cargo 实际来源、依赖图和 IPC。

真实窗口需要 Xvfb、图形依赖和配套核心程序。在[桌面仓库](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)运行 `MCB_RUNTIME_DIR=/absolute/path/to/bin cargo test --locked --test gui -- --ignored --nocapture --test-threads=1 --skip native_models --skip measure_frames`。验收解包产物时另设 `MCB_TEST_DESKTOP_BINARY` 指向桌面程序。

## 在本地运行

使用最新 stable Rust、Cargo 与 C 编译工具链。[工具链配置](rust-toolchain.toml)跟随 stable 通道。已用 rustup 的开发者可运行 `rustup update stable` 更新工具链。工程工具、测试替身和基准使用 Rust，通过 `cargo xtask` 统一调用。核心只需检出本仓库。Meros 由 Cargo 按[公开包和锁文件](docs/dependency-maintenance.md)解析。从仓库根目录运行以下检查。

```sh
cargo metadata --locked --format-version 1 --all-features > /dev/null
cargo xtask verify
cargo xtask check-clients
cargo test --locked -p mcbtodo --test workspace_root
cargo test --locked -p mcbtodo-client --test sdk_daily
cargo xtask smoke sdk
```

完整依赖解析会检查外部来源和锁文件。`--no-deps` 不能证明依赖可用。按[发行要求](docs/dependency-maintenance.md#准备发行)核对上游版本和原件摘要，在干净检出运行 `cargo xtask crate-check` 与 `cargo xtask release-check --sandbox`。

修改 [Rust SDK](docs/client-sdk.md) 时，单独检查 [外部消费者](examples/sdk-daily/Cargo.toml) 的锁文件和默认依赖。Linux 上的 `verify` 和 `ci` 会在独立 Cargo 工作区内运行它，验证两窗提交、丢失回复、计划、授权和撤权。额外的双向混版演练需要显式指定可信的 P1 核心程序，详见 SDK 手册。

按[操作示例](examples/README.md)在临时 HOME 用 `mcbtodo workspace init` 生成新根。要检查旧 Markdown 数据，用[固定回归输入](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.2/tests/fixtures/vault)只读运行以下命令。涉及写入时仅操作临时副本。个人库、配置、凭据、备份和运行状态留在仓库之外。

```sh
cargo run --locked --bin mcbtodo -- --vault tests/fixtures/vault --timezone Asia/Shanghai validate
cargo run --locked --bin mcbtodo -- --vault tests/fixtures/vault --timezone Asia/Shanghai outline
```

Linux 上只需构建一个核心程序。要运行真实服务，请使用独立测试账户或临时 HOME，先停掉同一工作区内其他版本的服务。

```sh
cargo build --locked -p mcbtodo --bin mcbtodo
```

使用构建目录中的 `mcbtodo` 按[示例](examples/README.md)运行，后台服务使用 `mcbtodo serve`。独立桌面 `mcbtodo-desktop` 的用法见[桌面指南](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md)。

## 怎样修改契约

1.0 前只维护当前版本的 API、IPC 和持久化格式，允许破坏性变更。改动时同步更新调用方、样例、测试和文档，删除被替代的入口。日常检查和发行验收都用当前构建。确有数据搬迁需求时，在副本上做一次性转换并独立核验。切换前保留原件，切换后要处理新增提交，禁止直接用旧副本覆盖。未知格式明确报错。可重建缓存可直接作废。

涉及 Vault 时，先区分[已批准的格式与 Scope 语义](docs/vault-standard.md)、[工程架构](docs/vault-architecture.md)、[单根操作](docs/workspace-root.md)和[旧 Markdown 演练](docs/vault-markdown.md)。标准变更写明影响到的决定，工程架构写明替换与退出条件。实现提交需要可复现的运行证据。设计阶段保留待验收项，勿在使用指南中提前承诺。

## 按受影响的路径验证

```sh
cargo xtask quick
cargo xtask verify
cargo xtask smoke daily
```

入口、平台要求和基准选择见[工程手册](docs/engineering.md)。日常验证自动构建同版程序。用 `cargo xtask smoke` 演练已解包的程序时可传 `--bin-dir DIR`。正式发行工具只从源码构建。

| 改动 | 追加检查 |
| --- | --- |
| 工作流、Worker、审批与恢复 | `cargo xtask smoke --sandbox`，在 Linux 环境准备 Bubblewrap 和 Nushell |
| 需要比较重构前后的行为 | 在 Linux 上按需运行 `cargo xtask replay --baseline /path/to/baseline/mcbtodo`，用相同输入对照两个构建 |
| Cargo 包 | 在干净检出中用 `cargo xtask crate-check` 解包编译、核对来源与许可。发布准备加 `--publish-dry-run` 预演，不上传 |
| systemd、计时或服务恢复 | [`cargo xtask smoke-systemd`](deploy/systemd/README.md)，需要可访问的用户管理器 |
| 交付归档 | 开发时用 `cargo xtask release-check --sandbox` 验证核心。正式核心标签上运行 `cargo xtask linux-dist --out-dir target/dist` 生成核心和 SDK。核心系统包和组合归档见[双标签打包](distro/README.md#linux-组合包)。按[发布工作流](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/release.md)复验安装、服务重启和当前版备份恢复 |
| 文档和示例 | [文档维护流程](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/documentation.md)，检查页面、标题链接和实际命令 |
| Vault 设计、写入与换机 | [语义评审](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/vault-design.md)、[事务与恢复](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/storage.md)、[跨库操作](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/sync.md) |
| 开发助手与路由 | `cargo xtask agent validate` 和 `cargo test --locked -p mcbtodo-xtask --test agents`，检查实际加载范围 |
| 边界与架构 | [开发](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/develop.md)、[架构](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/architecture.md)与[评审](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/review.md)流程 |

开发助手从[共享说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/instructions.md)和[工作流目录](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/README.md)加载上下文。可用 `cargo xtask agent prepare --harness codex --workflow review` 检查本地评审输入。

## Pull Request 与授权

用 [PR 模板](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.github/pull_request_template.md)说明场景、测试、未运行的检查及原因。引入第三方代码、文档、夹具、图片或生成资产时，列明来源、许可、署名和通知。来源或许可不明的材料先排除，详见[贡献接收](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.2/.agents/workflows/contribution.md)及[许可说明](docs/licensing.md)。

项目由维护者原创编写，项目与贡献按 [Apache-2.0](LICENSE) 的适用条款提交和分发。无需单独提交所有权证明、权利声明或私密法律文件。一般缺陷使用 GitHub Bug report 表单。敏感漏洞请查看[安全报告渠道](SECURITY.md)，避免在公开 Issue 和附件中披露细节。
