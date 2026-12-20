# 在本地验证 Nix 配方

[共享表达式](package.nix)使用仓库的 `Cargo.lock`，构建 `mcbtodo` 并建立相对符号链接 `mcb → mcbtodo`，安装 systemd 用户单元与许可。服务启动命令为 `$out/bin/mcbtodo serve`。输入过滤掉示例和个人 Vault。目标为 `x86_64-linux`、`aarch64-linux`。运行脚本工作流还需要宿主支持 Bubblewrap 和所选解释器。

[NUR](nur/default.nix) 与 [nixpkgs](nixpkgs/default.nix) 是本地入口，默认从根 Cargo 清单读取版本。以下示例在源码根目录运行，需要已配置的 `<nixpkgs>`。求值只验证元数据，能否安装还要实际完成构建。

配方应与源码来自同一次检出。0.5.0 标签内的服务文件假定程序安装在 `/usr/bin`，自 0.6.0 起配方会在安装时写入该次构建的 Nix store 路径。切换前停掉旧服务，确认用户目录中的自定义单元和覆盖配置，更新后核对 `systemctl --user show mcbtodo-daemon.service -p FragmentPath -p ExecStart`。

配方读取工作区的 `rust-version`，默认工具链满足要求时直接使用，否则从同一份 nixpkgs 选择对应的稳定版。若该版本也不可用，请更新 nixpkgs。Nix 的 Cargo 构建钩子会选用系统 SQLite，配方显式提供 pkg-config 和 SQLite。

使用 [nixpkgs 1e69be9](https://github.com/NixOS/nixpkgs/tree/1e69be93f90631933f1b6cb823bc985c152d2575) 的 Rust 1.100.0 和 SQLite 3.54.1 验证 0.5.0。AArch64 Linux 上两个本地入口使用同一构建结果，已验证日常工作、Scope 授权、跨日恢复、MCP 和 TUI。已用 `systemd-analyze --user verify` 检查修正后的单元，按其中的 `ExecStart` 运行守护进程，核对完成工作后下游解锁，重启后状态保留且提交没有重复。x86_64 Linux 只验证了求值和实例化。当前配方不含桌面程序，也未提交到 NUR 或 nixpkgs 上游。

0.6.0 使用同一份 nixpkgs 在 `aarch64-linux` 和 `x86_64-linux` 上完成求值与构建计划实例化，均生成 `mcbtodo-0.6.0.drv`。当时未执行 Nix 构建或向上游提交。

0.7.0 配方在能运行目标程序的构建机上检查 `mcbtodo --version` 与短名 `mcb --version`，验证服务单元使用本次输出目录，运行 `serve --help` 和 `service install --help`。两个版本输出的命令名分别为 `mcbtodo` 和 `mcb`。旧的独立服务程序和 Worker 不得出现在 `$out/bin`。

### 0.7.0 候选验证范围

NUR 和 nixpkgs 入口在 `aarch64-linux`、`x86_64-linux` 上都已求值，每个架构的两个入口生成相同的构建计划。AArch64 在私有 Nix store 中完成构建、安装检查、`nix-store --verify-path`、用户单元静态校验和日常工作区演练，包括重启、备份与恢复。将程序和运行依赖导入另一个空 store 后，在临时 profile 中安装、卸载并回退到已安装的一代，两个命令均可用。该演练只回退了安装状态。x86_64 尚未构建。

该宿主没有系统级 `/nix/store`，验证时在外层用户命名空间挂载了私有 store。宿主的 `/usr/bin/bwrap` 在该命名空间内显示为 UID 65534。Worker 按既有规则拒绝了这个无法确认属于 root 的运行时，沙箱工作流验收尚未通过。使用 Nix 运行脚本工作流前，在目标系统以普通用户核对系统工具的安装位置、所有权和隔离能力，并用下面的 `--sandbox` 演练验证。不要放宽文件所有权检查或扩大沙箱挂载。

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

在构建结果所在的同一系统运行。下列检查在临时工作区中执行，不启动个人的 systemd 用户服务。

```sh
nix-store --verify-path "$(readlink -f result)"
systemd-analyze --user verify result/lib/systemd/user/mcbtodo-daemon.service
cargo xtask smoke --bin-dir "$PWD/result/bin" daily
cargo xtask smoke --bin-dir "$PWD/result/bin" --sandbox workspace
```

当前锁文件由 crates.io 解析 Meros，独立构建无需相邻检出。发布源见[对应版本记录](../README.md#v050)。以下保留上游提交方案与 0.1.0 时点验证，其中的工具链和摘要只适用于当时的输入。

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
