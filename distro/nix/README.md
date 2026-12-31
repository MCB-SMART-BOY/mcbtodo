# 使用 Nix 构建 mcbtodo 核心发行包

想让终端程序、服务单元和工作流解释器都指向同一次构建，可以在 **x86_64-linux 或 aarch64-linux** 上原生构建这份配方。它产出一个核心程序，提供 CLI、TUI、MCP 和后台服务。桌面和外部 Agent 客户端另装。只想在 Linux 试用，直接[下载同架构的核心](../README.md#按平台安装)更快。

[共享配方](package.nix)有 [NUR](nur/default.nix) 和 [nixpkgs](nixpkgs/default.nix) 两个本地入口。它们都使用当前源码树。下面先核实发行输入，再让 Nix 比较两者的构建定义。**这里不要求把程序装进个人 profile，也不启用用户服务。**

## 从已准备好的发行源码构建

### 选一份完整输入

在目标架构的 Linux 上准备 Nix、可用的 `<nixpkgs>`、当前 stable Rust 与 Cargo。要复核 0.12.5，可用[对应的 Git 标签](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.5)完整检出，或从[发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.5)取 `mcbtodo-0.12.5-source.tar.gz` 和同名 `.sha256` 文件。后者包含配方与锁，只有部分文档，缺少完整测试夹具。复测工作流需完整 Git 检出。

使用下载的构建源码包时，在下载目录的 Bash 中执行。校验或解包失败就停下，不要在旧工作树里续跑。

```bash
archive=mcbtodo-0.12.5-source.tar.gz
sha256sum -c "$archive.sha256" &&
  unpack=$(mktemp -d) &&
  tar -xzf "$archive" -C "$unpack" &&
  cd "$unpack/mcbtodo-0.12.5"
```

### 先确认依赖来源

从包含 `Cargo.toml` 和 `distro/nix/` 的根目录执行。第一条只读本地清单和锁，应输出 `true`。第二条让 Cargo 完整解析，成功时没有标准输出。缺缓存时 Cargo 会下载依赖，已有缓存可追加 `--offline`。

```bash
nix-instantiate --eval --strict --expr 'import ./distro/nix/registry.nix ./.' &&
  cargo metadata --locked --all-features --format-version 1 > /dev/null
```

[来源检查](registry.nix)要求 `meros`、`meros-dag`、`libmeros` 各有唯一的 crates.io 锁记录和格式正确的 SHA-256，禁止用 patch 替换。直接声明须匹配锁中的版本，`libmeros` 可仅作为间接依赖。这一步没有验证下载字节，也没有编译程序。

出现 `requires one matching crates.io source and checksum` 时，先查提示中的包名。复现已发版本时，换回同一发行源里的清单和锁，重新校验文件。准备新版本时，等对应上游公开后再切换清单到注册表，重新生成锁并[逐包核对](../../docs/dependency-maintenance.md)。这个构建只带核心单仓，旁边再放一份 Meros 不会修复路径依赖。不要删锁或回退到旧版依赖。

### 比较入口并构建

留在源码根目录，确认上一步成功。首次运行需要取得带摘要的 rust-overlay 快照、工具链和构建依赖。若本机没有 `<nixpkgs>`，先按[发行工作流](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.5/.github/workflows/release-preparation.yml)的 Nix 步骤准备对应快照。使用可信的构建输入，尤其不要将本地私有配置放进待打包源码。

```bash
out=$(nix-build --no-out-link --expr '
  let pkgs = import <nixpkgs> {};
      package = import ./distro/nix/nixpkgs { inherit pkgs; };
      nur = (import ./distro/nix/nur { inherit pkgs; }).mcbtodo;
  in assert package.drvPath == nur.drvPath; package') &&
  printf '核心构建目录 %s\n' "$out" &&
  nix-store --verify-path "$out" &&
  test -s "$out/share/mcbtodo/sandbox-libraries" &&
  "$out/bin/mcbtodo" --build-info
```

两个入口的 `drvPath` 不同就会中止。最后一行应报告 `mcbtodo`、版本 `0.12.5`、`workspace_ipc` 为 `13`，`workspace_contract` 为 `segments-v2.plan-set-v2.vault-v1.errors-v1`。如果版本不同，先检查实际源码和构建目录，勿用 PATH 中的旧程序代验。其他版本按[配对表](../../docs/compatibility.md)核对。

记下打印的绝对目录。这里用了 `--no-out-link`，不创建 `result` 链接。需要长期使用时请按自己的 Nix 部署方式保留该输出，再[切换用户服务](../../deploy/systemd/README.md#从旧版或其他渠道迁移)。仅构建或更新 profile 不会切换已运行的进程。

| 要核对的内容 | 在这份输出中查找 |
| --- | --- |
| 核心与服务 | `$out/bin/mcbtodo` 和 `$out/lib/systemd/user/mcbtodo-daemon.service`，`ExecStart` 指向同一程序并单独传入 `serve` |
| 许可和第三方通知 | `$out/share/licenses/mcbtodo/`。0.12.0 的通知含包外链接，完整说明见[同版原文](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/docs/third-party-notices.md) |
| 工作流运行库 | `$out/share/mcbtodo/sandbox-libraries`，内容由构建阶段生成。更新时随程序一同切换 |

## Local Evaluation

只想看包名、主程序和支持的平台时，在源码根目录求值。需要可用的 nixpkgs。预期 `name` 为 `mcbtodo-0.12.5`，`mainProgram` 为 `mcbtodo`，平台为开头的两项。

```bash
nix-instantiate --eval --strict --json --expr '
  let pkgs = import <nixpkgs> {};
      package = import ./distro/nix/nixpkgs { inherit pkgs; };
  in {
    name = package.name;
    mainProgram = package.meta.mainProgram;
    platforms = package.meta.platforms;
  }
'
```

配方在原生安装检查中验证版本、契约字段、`serve --help` 和服务单元，并用临时 HOME 生成单元逐字比较。它关闭了构建中的全套 Cargo 测试。完整仓库另用[工程检查](../../docs/engineering.md)验证。下面两步才会用**本次 Nix 输出**运行日常操作和沙箱场景。

请在对应版本的**完整 Git 检出**根目录运行。使用同一个 Bash，若换窗口，执行 `read -r out` 并输入此前记录的 store 绝对路径。若程序不存在或版本不符，回到构建步骤，切勿指向另一个安装。需要 Bubblewrap、可用的用户命名空间、Rust 编译器、C 链接器和 glibc 静态库。测试在临时目录准备样本。

```bash
test -x "${out:?请先找到本次构建目录}/bin/mcbtodo" &&
  test -d tests/fixtures/vault &&
  env -u MCB_SESSION TMPDIR=/tmp cargo xtask smoke --bin-dir "$out/bin" daily &&
  env -u MCB_SESSION TMPDIR=/tmp cargo xtask smoke --bin-dir "$out/bin" --sandbox workspace
```

`daily` 检查日常操作，`--sandbox workspace` 还会核对 Bash 文件可见范围、Nushell 执行已授权工作流、独立插件请求、失败记录和回执。有 systemd 的测试环境可另用 `systemd-analyze --user verify "$out/lib/systemd/user/mcbtodo-daemon.service"` 检查单元。上一版 0.12.2 的[发行任务](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/52458948175)在两种 Linux 架构分别构建并运行了上述两组烟测。这份记录不代表目标机器的命名空间或登录服务配置已通过。

## Workflow 的隔离要求

程序能启动但工作流失败时，按以下顺序核对。不要通过放宽目录权限或映射整个 store 规避失败。

1. **宿主支持。** 多用户 Nix 环境中用普通用户运行，内核和宿主策略须允许 Bubblewrap 创建用户命名空间。配方在编译时固定 Bubblewrap、非交互 Bash、Nushell 和 glibc 加载器的 store 路径，改 PATH 不会替换它们。
2. **文件与权限。** 使用的 store 文件和各级目录必须属于 root，禁止组和其他用户写入。仅 `/nix/store` 本身可组写且带 sticky 位。未映射的属主、清单不符或命名空间不可用会阻止执行。用 `nix-store --verify-path "$out"` 核对输出，缺清单时用原始输入重建。
3. **挂载范围。** 构建时检查 Bash、Nushell 和核心的 ELF 解释器，用同一加载器解析依赖，将库名和规范路径写入清单。[Worker](../../crates/execution/src/sandbox/nix.rs) 重新解析本次使用的程序，只读挂载清单中匹配的文件到 `/runtime`。沙箱的 `/nix/store` 只含加载器及其父目录。脚本中的 `/usr/bin/bash` 和 `/usr/bin/nu` 指向沙箱内程序。
4. **外部客户端。** Codex 工作流中继只从本次核心镜像启动。独立插件和 Codex 仍需受保护的安装路径和自包含程序。SDK 的受限原生 Agent 会话另需 `/usr` 下的程序和 `/usr/bin/bwrap`。本人在桌面里选择本机项目时，请先核对[程序和会话权限](../../docs/agent-programs.md)。

### 可选的 Codex 离线探针

适合维护者在完整 Git 检出中检查中继。令 `CODEX` 为受保护、自包含的 Codex 可执行文件绝对路径，避免版本管理器的转发脚本。探针用本地回放应答。NixOS 上测试驱动还需能找到 `/run/current-system/sw/bin/bwrap`。没有通用 `/lib` 时需要静态链接测试驱动，先准备可用的 stable Rust、C 链接器与 glibc 静态库，例如在适当的 nixpkgs 快照下用 `nix-shell -p rustc cargo gcc glibc.static`。

```bash
host=$(rustc -vV | sed -n 's/^host: //p')
test -n "$host" &&
  test -x "${out:?请先找到本次构建目录}/bin/mcbtodo" &&
  test -x "${CODEX:?请先指定 Codex 绝对路径}" &&
  RUSTFLAGS="-C target-feature=+crt-static" cargo run --locked --target "$host" \
    -p mcbtodo-xtask --bin xtask -- codex-probe --bin-dir "$out/bin" --codex "$CODEX"
```

由 Cargo 直接启动本次编译的测试驱动，允许自定义 `CARGO_TARGET_DIR`。先看[探针](../../xtask/src/codex_probe.rs)的离线初始化、中断和流式应答是否通过，再看工作流的授权、取消、超时和恢复。仅第一组成功不能证明中继可用。

## 刷新 stable 工具链

仅维护发行配方时需要。nixpkgs 提供构建环境、pkg-config 与 SQLite。配方用 [rust-overlay](https://github.com/oxalica/rust-overlay) 的固定快照选择 `rust-bin.stable.latest.minimal`，将同一版 rustc、Cargo 和标准库交给 `makeRustPlatform`。这会选取**该快照**收录的最新 stable。构建日志会打印并核对编译器与 Cargo 版本。

先比对 [Rust 官方 stable 清单](https://static.rust-lang.org/dist/channel-rust-stable.toml)和 [rust-overlay 的 stable 索引](https://github.com/oxalica/rust-overlay/blob/master/manifests/stable/default.nix)，选择已收录目标 stable 的完整提交号，保存为 `REV`。再计算解包摘要。

```bash
nix-prefetch-url --unpack "https://github.com/oxalica/rust-overlay/archive/${REV:?请先指定完整提交号}.tar.gz"
```

将 `package.nix` 中的归档提交号和 `sha256` 一起更新。可直接使用 Nix Base32 摘要，避免浮动分支。两种 Linux 架构都要重建、核对日志并完成安装与沙箱检查。

## NUR Entry

[nur/default.nix](nur/default.nix) 接受 `pkgs`，返回含 `mcbtodo` 的集合。这里提供本地求值入口，不能据此推断 NUR 已收录。准备上游提交时，用精简的独立包仓库保留 `package.nix`、同目录的 `registry.nix` 和导出 `mcbtodo` 的顶层 `default.nix`。改为取回固定发行源码并核对摘要。按提交时的上游流程申请注册。

## Nixpkgs Entry

[nixpkgs/default.nix](nixpkgs/default.nix) 直接返回构建定义。准备 nixpkgs 提案时，将两个配方文件放入相应的包目录，设定精确的上游发行源码和版本。不要沿用本仓跨目录的 `../package.nix` 引用。发行附件的 SHA-256 校验压缩文件，按内容寻址的取源方式还需为同一来源计算对应的 NAR 摘要。nixpkgs 与 NUR 需要分别提交。

## v0.7.0 verification

[当时的发行任务](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50662394146)在两种 Linux 架构构建核心，验证两个入口在各自平台解析到同一构建定义，并运行日常和沙箱演练。另在 AArch64 NixOS 虚拟机测试过 profile 回退、用户及系统提供的服务单元，以及缺少运行库清单时的拒绝。这段记录只对应 0.7.0。

## v0.1.0 Status

[0.1.0 发行页](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.1.0)的构建源码归档 SHA-256 为 `fb15e9fae29a69b8b6852bb2c05926e718ac01195833ee65be52e8e2fc2ef037`。当时验证的 nixpkgs 快照提供 Rust 1.99.1，求值通过，Cargo 因要求 Rust 1.100 中止构建。该版未申请 NUR 注册或 nixpkgs 收录。

## Upstream Requirement Evidence

以下是 2026-11-23 核对的贡献流程，提交前请重新查阅上游说明。

- [NUR 仓库说明](https://github.com/nix-community/NUR/blob/master/README.md#how-to-add-your-own-repository)当时要求顶层 `default.nix` 使用传入的 `pkgs` 返回构建定义，在 `repos.json` 注册，运行 `bin/nur update` 并向 `nix-community/NUR` 提交 PR。也支持 `file` 指定入口，建议保持仓库精简。
- [nixpkgs 的 by-name 布局](https://github.com/NixOS/nixpkgs/blob/master/pkgs/by-name/README.md)要求定义位于 `pkgs/by-name/<2-char>/<name>/package.nix`，避免引用包目录外的文件。
- [nixpkgs 贡献指南](https://github.com/NixOS/nixpkgs/blob/master/CONTRIBUTING.md#how-to-create-pull-requests)要求测试、建议启用沙箱，并仅报告实际构建的平台。

[返回发行说明](../README.md) · [完整手册](../../docs/README.md)
