# 使用 Nix 安装 mcbtodo 核心

[共享配方](package.nix)面向 `x86_64-linux` 和 `aarch64-linux`，在目标架构原生构建。包内有一份 `$out/bin/mcbtodo`、systemd 用户单元、许可和沙箱依赖清单。服务启动命令为 `$out/bin/mcbtodo serve`。配方从工作区读取版本、Rust 要求和 Cargo 锁文件，使用同一份 nixpkgs 的稳定 Rust 工具链、pkg-config 和 SQLite。缺少所需 Rust 版本时请更新 nixpkgs。

[NUR](nur/default.nix) 与 [nixpkgs](nixpkgs/default.nix) 是本地入口。使用与配方同一次检出的源码，切换前退出旧服务并保留用户自定义单元。安装后核对 `systemctl --user show mcbtodo-daemon.service -p FragmentPath -p ExecStart`，确认生效配置使用本次输出。

## 从 0.7.4 发行源码构建

将 [0.7.4 源码归档](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.4/mcbtodo-0.7.4-source.tar.gz)和[校验文件](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.4/mcbtodo-0.7.4-source.tar.gz.sha256)下载到同一个空目录。需要多用户 Nix 和提供 Rust 1.100 或更新版本的 `<nixpkgs>`。在下载目录中执行下列命令。

```sh
sha256sum -c mcbtodo-0.7.4-source.tar.gz.sha256 || exit 1
tar -xzf mcbtodo-0.7.4-source.tar.gz || exit 1
cd mcbtodo-0.7.4 || exit 1
nix-build distro/nix/nixpkgs || exit 1
./result/bin/mcbtodo --version
```

版本应为 `mcbtodo 0.7.4`。切换运行中的服务见[升级说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.7.4/docs/release-0.7.4.md)。下文的 0.7.0 固定哈希只适用于旧版示例。

## 从 0.7.0 正式源码构建

使用多用户 Nix 和能提供 Rust 1.100 或更新版本的 `<nixpkgs>`。以下命令从 [GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.7.0) 获取本项目的发行源码，按固定哈希验证解包内容。两套入口均随源码提供，尚未在 NUR 或 nixpkgs 上游收录。

```sh
nix-build --expr '
  let
    src = builtins.fetchTarball {
      url = "https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/mcbtodo-0.7.0-source.tar.gz";
      sha256 = "14hvl76r6zyq1zfyng7nsk78knazj11w8q9983sqar88h25b3qsb";
    };
  in import (src + "/distro/nix/nixpkgs") {}
'
./result/bin/mcbtodo --version
```

`fetchTarball` 使用去掉顶层目录后解包树的 NAR 哈希。若已下载[源码归档](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/mcbtodo-0.7.0-source.tar.gz)和[同名校验文件](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/mcbtodo-0.7.0-source.tar.gz.sha256)，则在空目录中核对压缩文件的 SHA-256 后解包构建。

```sh
sha256sum -c mcbtodo-0.7.0-source.tar.gz.sha256 || exit 1
tar -xzf mcbtodo-0.7.0-source.tar.gz || exit 1
cd mcbtodo-0.7.0 || exit 1
nix-build distro/nix/nixpkgs
./result/bin/mcbtodo --version
```

任一方式应显示 `mcbtodo 0.7.0`。需要长期使用时将构建结果加入自己的 profile 或系统配置。切换版本后按[服务指南](../../deploy/systemd/README.md)检查用户单元并重启服务。profile 回退不会恢复工作区数据，须遵守[停写和回退条件](../../docs/release-0.7.md#回退仅限未写入的切换)。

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

以下复验需要在构建结果所在的同一系统使用完整的 `v0.7.0` 标签检出。精简发行源码不包含全部测试夹具。将 `result` 指向待测构建结果。下列检查在临时工作区中执行，不启动个人的 systemd 用户服务。测试工具会调用 Rust 编译器和 C 链接器，生成静态 ELF 工作流样例，需准备 glibc 的静态库。

```sh
nix-store --verify-path "$(readlink -f result)"
systemd-analyze --user verify result/lib/systemd/user/mcbtodo-daemon.service
cargo xtask smoke --bin-dir "$PWD/result/bin" daily
cargo xtask smoke --bin-dir "$PWD/result/bin" --sandbox workspace
```

`--sandbox` 实测 Bash 的文件可见范围、Nushell 执行已授权的固定工作流和独立插件请求，并核对失败记录和工作区回执。要验证 Codex 中继，还需单独运行离线探针。NixOS 上把 Bubblewrap 加入系统包，确保测试驱动能从 `/run/current-system/sw/bin` 找到它。生产 Worker 一直使用配方固定的 Bubblewrap。

下例的 `CODEX` 指向受保护的自包含 Codex，测试使用回放应答。没有通用 `/lib` 的系统需要静态链接测试驱动，以便在隔离环境运行本地模拟服务。例如 nixpkgs `1e69be9` 可用 `nix-shell -p rustPackages_1_100.rustc rustPackages_1_100.cargo gcc glibc.static` 准备工具和静态库。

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

The [0.7.0 source archive](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/mcbtodo-0.7.0-source.tar.gz) unpacks to the
NAR hash `sha256-S+OxioAIZYX1QClhxEOQX9mJztT2POvdD9h/k82hG5I=`.
Use this value with `fetchzip` or the equivalent base32 value in the
`builtins.fetchTarball` example above. Use the [archive checksum](https://github.com/MCB-SMART-BOY/mcbtodo/releases/download/v0.7.0/mcbtodo-0.7.0-source.tar.gz.sha256)
when verifying the compressed file itself. `cargoLock.lockFile` imports
the committed Cargo lockfile.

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
