# 参与 mcbtodo 开发

从一个能复现的用户场景开始。先读[使用说明](README.md)和[当前架构](docs/architecture.md)，再对照[设计目标](docs/design.md)。改动范围、验证方法、未覆盖风险应当能在一次评审里说明清楚。

## 在本地运行

使用最新 stable Rust、Cargo 与 C 编译工具链。Cargo 按锁文件从 crates.io 解析 Meros，无需相邻的源码仓库。先在仓库根目录只读检查公开样例。

```sh
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai outline
```

写入演示使用[临时副本](examples/README.md)。`tests/fixtures/vault/` 存放固定回归输入，`examples/vault/` 新建文件默认由 Git 忽略。要添加已审阅的公开样例时，逐个指定 `git add -f -- <路径>`。个人库、配置、凭据、备份和运行状态留在仓库之外。

Linux 上构建四个同版程序。要运行真实服务，请使用独立测试账户或临时 HOME，先停掉同一工作区内其他版本的服务。

```sh
cargo build --locked --workspace --bin mcb --bin mcbtodo --bin mcbtodo-daemon --bin mcbtodo-worker
```

使用构建目录中的程序按[首次使用](README.md#开始使用)运行。桌面预览另有 [GUI 工程](docs/gui-daily.md)。

## 按受影响的路径验证

```sh
cargo xtask agent validate
cargo xtask check
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
```

`check` 覆盖格式、Clippy 和工作区测试。集成演练先构建发行程序。

```sh
cargo build --release --locked --workspace --bin mcb --bin mcbtodo --bin mcbtodo-daemon --bin mcbtodo-worker
cargo xtask smoke
```

| 改动 | 追加检查 |
| --- | --- |
| 工作流、Worker、审批与恢复 | `cargo xtask smoke --sandbox`，在 Linux 环境准备 Bubblewrap 和 Nushell |
| systemd、计时或服务恢复 | [`cargo xtask smoke-systemd`](deploy/systemd/README.md)，需要可访问的用户管理器 |
| 交付归档 | `cargo xtask package` 和 [发布工作流](.agents/workflows/release.md)，核实目标架构及归档中的命令 |
| 文档和示例 | [文档维护流程](.agents/workflows/documentation.md)，检查页面、标题链接和实际命令 |
| 边界与架构 | [开发](.agents/workflows/develop.md)、[架构](.agents/workflows/architecture.md)与[评审](.agents/workflows/review.md)流程 |

开发助手从[共享说明](.agents/instructions.md)和[工作流目录](.agents/README.md)加载上下文。可用 `cargo xtask agent prepare --harness codex --workflow review --offline` 检查本地评审输入。

## Pull Request 与授权

用 [PR 模板](.github/pull_request_template.md)说明场景、测试、未运行的检查及原因。引入第三方代码、文档、夹具、图片或生成资产时，列明来源、许可、署名和通知。来源或许可不明的材料先排除，详见[贡献接收](.agents/workflows/contribution.md)及[许可说明](docs/licensing.md)。

项目由维护者原创编写，项目与贡献按 [Apache-2.0](LICENSE) 的适用条款提交和分发。无需单独提交所有权证明、权利声明或私密法律文件。一般缺陷使用 GitHub Bug report 表单。敏感漏洞请查看[安全报告渠道](SECURITY.md)，避免在公开 Issue 和附件中披露细节。
