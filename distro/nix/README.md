# 使用 Nix 安装 mcbtodo 核心

[共享配方](package.nix)面向 `x86_64-linux` 和 `aarch64-linux`，在目标架构原生构建。包内有一份 `$out/bin/mcbtodo`、systemd 用户单元、许可和沙箱依赖清单。服务启动命令为 `$out/bin/mcbtodo serve`。配方从工作区读取版本、Rust 最低要求和 Cargo 锁文件。nixpkgs 提供构建环境、pkg-config 与 SQLite。[rust-overlay](https://github.com/oxalica/rust-overlay) 的固定快照从官方发行清单选择 `rust-bin.stable.latest.minimal`，将同一版 rustc、Cargo 和标准库交给 `makeRustPlatform`。首次求值需要取回带摘要的快照。构建日志会打印并核对编译器和 Cargo 版本。

[NUR](nur/default.nix) 与 [nixpkgs](nixpkgs/default.nix) 是本地入口。使用与配方同一次检出的源码，切换前退出旧服务并保留用户自定义单元。安装后核对 `systemctl --user show mcbtodo-daemon.service -p FragmentPath -p ExecStart`，确认生效配置使用本次输出。

## 从 0.11.0 源码构建

在 0.11.0 源码根目录运行以下命令。使用同一份源码中的 Nix 配方和 Cargo.lock。构建完成后，核对核心版本和[工作区协议](../../docs/release-0.11.md)。切换前保留原程序和原工作区。

```sh
nix-build --expr 'let pkgs = import <nixpkgs> {}; in pkgs.callPackage ./distro/nix/package.nix { src = ./.; }'
./result/bin/mcbtodo --build-info
```

## 刷新 stable 工具链

发行前先核对 [Rust 官方 stable 清单](https://static.rust-lang.org/dist/channel-rust-stable.toml) 和 [rust-overlay 的 stable 索引](https://github.com/oxalica/rust-overlay/blob/master/manifests/stable/default.nix)。选择已收录当前 stable 的完整提交号，设为 `REV`。用下列命令计算该提交解包后的摘要。

```sh
nix-prefetch-url --unpack "https://github.com/oxalica/rust-overlay/archive/$REV.tar.gz"
```

将 `package.nix` 中的归档提交号和 `sha256` 一起更新。可直接使用上一步的 Nix Base32 摘要。不要改用浮动分支。分别在两种 Linux 架构上重建，核对日志中的 `rustc --version` 和 `cargo --version` 与本次 stable 一致，并完成下方的安装与沙箱检查。

## 复验历史 0.10.0 发行源码

需要多用户 Nix 和提供 Rust 1.100 或更新版本的 `<nixpkgs>`。从 [0.10.0 发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.10.0)下载源码归档、修订版 Nix 配方和各自的 `.sha256` 文件，放入同一空目录。标签内的原配方在 nixpkgs 要求系统 AWS-LC 时会构建失败。修订版从 Cargo 锁定的源码构建 AWS-LC，继续使用系统 SQLite。

```sh
sha256sum -c mcbtodo-0.10.0-source.tar.gz.sha256 || exit 1
sha256sum -c mcbtodo-0.10.0-package.nix.sha256 || exit 1
tar -xzf mcbtodo-0.10.0-source.tar.gz || exit 1
nix-build --expr '
  let pkgs = import <nixpkgs> {};
  in pkgs.callPackage ./mcbtodo-0.10.0-package.nix { src = ./mcbtodo-0.10.0; }
' || exit 1
./result/bin/mcbtodo --version
./result/bin/mcbtodo --build-info
```

版本应为 `mcbtodo 0.10.0`，`workspace_ipc` 应为 `9`。本版可与 SDK 0.11.0 配合。仍依赖 IPC 5 的 Desktop 0.10.1 需继续使用原核心和原工作区。切换运行中的服务见[升级说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.10.0/docs/release-0.10.md)。NUR 与 nixpkgs 目录均为本仓库的构建入口。

## Workflow 的隔离要求

- 在多用户 Nix 环境中以普通用户运行，需要内核允许用户命名空间。配方在构建时固定 Bubblewrap、非交互 Bash、Nushell 和 glibc 加载器的具体 store 路径。修改运行时的 PATH 或环境变量不会改变它们。
- 构建阶段检查 Bash、Nushell 和核心的 ELF 解释器，由对应的加载器解析最终依赖，按库名和规范路径写入 `$out/share/mcbtodo/sandbox-libraries`。Worker 启动时重新解析本次使用的程序，只读挂载清单中与本次依赖匹配的文件到 `/runtime`。沙箱内的 `/nix/store` 仅含加载器文件及其父目录。脚本中的 `/usr/bin/bash` 和 `/usr/bin/nu` 均指向沙箱内的对应程序。
- store 中被使用的文件及各级目录必须属于 root，禁止组和其他用户写入。仅 `/nix/store` 目录本身允许组可写且带 sticky 位。未映射的文件属主、清单不符或命名空间不可用都会阻止执行。不要把个人可写目录映射为系统 store。
- Codex 工作流中继只从本次安装的核心镜像启动。独立插件和 Codex 仍需受保护的安装路径与自包含的可执行文件。SDK 原生 Agent 会话单独要求 `/usr` 下的系统安装及 `/usr/bin/bwrap`。Nix 终端包不提供这些外部客户端或桌面程序。

## Local Evaluation

检查包名、主程序和平台。

```sh
nix-instantiate --eval --strict --json --expr '
  let
    pkgs = import <nixpkgs> {};
    package = pkgs.callPackage ./distro/nix/package.nix {
      src = ./.;
    };
  in {
    name = package.name;
    mainProgram = package.meta.mainProgram;
    platforms = package.meta.platforms;
  }
'
```

在可用的 Nix 构建环境运行。

```sh
nix-build --expr '
  let pkgs = import <nixpkgs> {};
  in pkgs.callPackage ./distro/nix/package.nix {
    src = ./.;
  }
'
```

以下复验需要在构建结果所在的同一系统使用完整的 `v0.10.0` 标签检出。精简发行源码不包含全部测试夹具。将 `result` 指向待测构建结果。下列检查在临时工作区中执行，不启动个人的 systemd 用户服务。测试工具会调用 Rust 编译器和 C 链接器，生成静态 ELF 工作流样例，需准备 glibc 的静态库。

```sh
nix-store --verify-path "$(readlink -f result)"
systemd-analyze --user verify result/lib/systemd/user/mcbtodo-daemon.service
cargo xtask smoke --bin-dir "$PWD/result/bin" daily
cargo xtask smoke --bin-dir "$PWD/result/bin" --sandbox workspace
```

`--sandbox` 实测 Bash 的文件可见范围、Nushell 执行已授权的固定工作流和独立插件请求，并核对失败记录和工作区回执。要验证 Codex 中继，还需单独运行离线探针。NixOS 上把 Bubblewrap 加入系统包，确保测试驱动能从 `/run/current-system/sw/bin` 找到它。生产 Worker 一直使用配方固定的 Bubblewrap。

下例的 `CODEX` 指向受保护的自包含 Codex，测试使用回放应答。没有通用 `/lib` 的系统需要静态链接测试驱动，以便在隔离环境运行本地模拟服务。用近期 nixpkgs 的 `nix-shell -p rustc cargo gcc glibc.static` 准备稳定工具链和静态库。

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
RUSTFLAGS="-C target-feature=+crt-static" cargo build --locked --target "$host" -p mcbtodo-xtask
"target/$host/debug/xtask" codex-probe --bin-dir "$PWD/result/bin" --codex "$CODEX"
```

当前锁文件由 crates.io 解析 Meros，独立构建无需相邻检出。以下历史摘要只对应当时的输入。

## NUR Entry

`nur/default.nix` follows the NUR repository function contract and exposes
`mcbtodo` for local evaluation. It is not the package repository submitted to
NUR and does not claim that the package is registered there.

The checked-in entry can be evaluated from this repository. For an upstream
NUR submission, make a dedicated, slim package repository containing the
shared `package.nix` and a root `default.nix` that exposes `mcbtodo`. The
published package recipe should fetch a fixed, tagged source release rather
than package the entire project repository. Add that public repository to
NUR's central `repos.json` (or use its `file` field while preparing the
repository layout); NUR updates and evaluates registered repositories and the
central manifest change is submitted as a reviewed PR.

## Nixpkgs Entry

`nixpkgs/default.nix` is a local evaluation entry for the shared expression.
For a nixpkgs change, submit the shared derivation as a self-contained
`package.nix` in the appropriate nixpkgs package directory, with `src` set to
the exact upstream release source and `version` set to that release version.
Nixpkgs' `pkgs/by-name` package definitions cannot refer to files outside
their own directory, so do not make the upstream package depend on this
repository's relative `../package.nix`. Follow nixpkgs' current package layout
and review requirements at submission time.

Use the release SHA-256 sidecar to check the compressed file. Compute the NAR hash for that same release when using a content-addressed fetcher.

NUR and nixpkgs are separate upstream contribution paths. A NUR package
repository is registered through a `repos.json` pull request to
`nix-community/NUR`; a nixpkgs package is proposed as a pull request to
`NixOS/nixpkgs`.

## v0.7.0 verification

The [release jobs](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50662394146)
built the Nix core on x86_64 and AArch64 Linux, checked that both entry points
resolve to the same derivation on each platform, and exercised daily work and
the sandbox. A separate AArch64 NixOS guest also tested profile rollback,
user and system-provided service units, and rejection of a missing runtime
dependency list.

## v0.1.0 Status

The tagged source archive is published at the v0.1.0 GitHub Release. Its
verified SHA-256 is
`fb15e9fae29a69b8b6852bb2c05926e718ac01195833ee65be52e8e2fc2ef037`.
The Nixpkgs snapshot tested for 0.1.0 provided Rust 1.99.1. Evaluation
passed, but Cargo required Rust 1.100 and stopped the build. No NUR
registration or nixpkgs submission was made for that release.

## Upstream Requirement Evidence

Checked 2026-11-23:

- NUR's [repository instructions](https://github.com/nix-community/NUR/blob/master/README.md#how-to-add-your-own-repository)
  require a top-level `default.nix` returning derivations from the supplied
  `pkgs`, register repositories through `repos.json`, run `bin/nur update`,
  and open a PR. They also support a `file` path and recommend keeping repos
  slim because evaluators download and hash them.
- Nixpkgs' [by-name package layout](https://github.com/NixOS/nixpkgs/blob/master/pkgs/by-name/README.md)
  defines top-level packages under `pkgs/by-name/<2-char>/<name>/package.nix`
  and disallows references to files outside that package directory.
- Nixpkgs' [contribution guide](https://github.com/NixOS/nixpkgs/blob/master/CONTRIBUTING.md#how-to-create-pull-requests)
  requires testing and asks PR authors to test with sandboxing and report
  only platforms they actually built on.
- The v0.1.0 [GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.1.0)
  provides the source archive and checksum used in the status above.
