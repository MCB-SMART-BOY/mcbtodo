# 在本地验证 Nix 配方

[共享表达式](package.nix)使用仓库的 `Cargo.lock`，构建两个 CLI 入口、Daemon 和 Worker，并安装 systemd 用户单元与许可。输入过滤掉示例和个人 Vault。目标为 `x86_64-linux`、`aarch64-linux`。运行脚本工作流还需要宿主支持 Bubblewrap 和所选解释器。

[NUR](nur/default.nix) 与 [nixpkgs](nixpkgs/default.nix) 是本地入口，默认从根 Cargo 清单读取版本。以下示例在源码根目录运行，需要已配置的 `<nixpkgs>`。求值只验证元数据，能否安装还要实际完成构建。

请用主分支配方构建 0.4.1。配方读取工作区的 `rust-version`，默认工具链满足要求时直接使用，否则从同一份 nixpkgs 选择对应的稳定版。若该版本也不可用，请更新 nixpkgs。Nix 的 Cargo 构建钩子会选用系统 SQLite，配方显式提供 pkg-config 和 SQLite。标签内旧配方缺少这两项依赖。

0.4.1 在 AArch64 Linux 上用 [nixpkgs 1e69be9](https://github.com/NixOS/nixpkgs/tree/1e69be93f90631933f1b6cb823bc985c152d2575) 的 Rust 1.100.0 实际构建。两个本地入口解析到相同构建，四个终端程序通过 `daily`、`shell`、`resident` 三组检查。这里没有发布到 NUR 或 nixpkgs 上游。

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

当前锁文件由 crates.io 解析 Meros，独立构建无需相邻检出。发布源见[对应版本记录](../README.md#v041)。以下保留上游提交方案与 0.1.0 时点验证，其中的工具链和摘要只适用于当时的输入。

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

Do not merge a made-up fixed-output hash into either channel. The v0.1.0
release archive has verified SHA-256
`fb15e9fae29a69b8b6852bb2c05926e718ac01195833ee65be52e8e2fc2ef037`;
use that hash when pinning this exact archive. `cargoLock.lockFile` imports
the committed Cargo lockfile without requiring a guessed aggregate Cargo
vendor hash; this repository has no Git-sourced Cargo dependencies.

NUR and nixpkgs are separate upstream contribution paths. A NUR package
repository is registered through a `repos.json` pull request to
`nix-community/NUR`; a nixpkgs package is proposed as a pull request to
`NixOS/nixpkgs`.

## v0.1.0 Status

The tagged source archive is published at the v0.1.0 GitHub Release. Its
verified SHA-256 is
`fb15e9fae29a69b8b6852bb2c05926e718ac01195833ee65be52e8e2fc2ef037`.
Nix evaluation against current nixpkgs unstable succeeds, but a real package
build is blocked because the project declares Rust 1.100 and current nixpkgs
provides Rust 1.99.1. The build correctly fails Cargo's `rust-version` check.

No NUR repository or registration PR, and no nixpkgs PR, has been submitted.
These channels remain blocked until the package can build with the toolchain
available from nixpkgs unstable. The nixpkgs candidate was based on the
current upstream branch and passed formatting and evaluation checks, but it
was not pushed because the actual build failed. Do not report either package
as available or accepted.

The repository-local Nix expressions do not create a GitHub Release, publish a
NUR repository, or submit a nixpkgs change.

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
