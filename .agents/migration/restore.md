# 新机恢复

## 检出与工具

安装 Git、Rust/Cargo、Clippy 和 rustfmt。已复跑的平台为 Linux AArch64，Rust 1.100.0。快照包含 `Cargo.lock`。Linux 图形构建需要系统编译工具、`pkg-config`、XKB 和图形后端开发库，具体依赖随发行版变化。工作流沙盒回放需要 Bubblewrap，以及测试用 Bash／Nushell。原生性能采样用 `uv`，排程回放用 Bun。

```sh
git clone --branch migration/device-20261130/checkout https://github.com/MCB-SMART-BOY/mcbtodo.git
cd mcbtodo
cargo fetch --locked
cargo xtask agent validate
cargo xtask check
cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate
cargo run --locked --offline -p mcbtodo-gui -- --help
```

GUI 依赖 crates.io 上锁定的 `gpui-kit 0.11.0` 与 `gpui-pre 0.3.14`。GPUI Kit crate 的锁定 SHA-256 为 `60c0655c4af9fe268693531ebfe6d322809e7771e8a5cd5faceca358d479dd90`。首次安装使用 `cargo fetch --locked` 获取依赖。离线构建依赖已校验的 Cargo 缓存。GUI 启动后通过默认 Vault 的 Daemon 使用日历、议程和专注计时。终端界面为 `cargo run --locked` 的默认入口，CLI 可用 `--vault` 指定外部 Vault。

## 隔离运行

先构建二进制，再用私有临时 HOME 启动程序。每次写入测试使用新建目录或 fixture 副本。运行实际 GUI 需要允许测试用户访问图形会话。需要 Wayland 时使用隔离测试账号和测试图形会话，保留该会话生成的运行时目录。

```sh
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker -p mcbtodo-gui
mkdir -p "$HOME/.local/state"
test_home=$(mktemp -d "$HOME/.local/state/mcbtodo-replay.XXXXXXXX")
mkdir -p "$test_home"/{home,config,data,state,run,vault}
chmod 700 "$test_home/run"
cp -a examples/vault/. "$test_home/vault/"
bins="$PWD/target/debug"
env HOME="$test_home/home" XDG_CONFIG_HOME="$test_home/config" XDG_DATA_HOME="$test_home/data" XDG_STATE_HOME="$test_home/state" XDG_RUNTIME_DIR="$test_home/run" PATH="$bins:$PATH" \
    "$bins/mcbtodo" --vault "$test_home/vault" --timezone Asia/Shanghai validate
```

用相同环境执行 `mcbtodo init` 可建立独立的默认 Vault。在相同环境启动前台 `mcbtodo-daemon`，用另一个终端启动 `mcbtodo`。GUI 应在隔离桌面会话中连接该 Daemon，可先以 `--help` 验证二进制无需显示器启动。用户配置、键位和 Vault 位置见[用户指南](../../README.md#数据位置与设置)，备份范围及恢复见[存储与同步](../../docs/storage-and-sync.md#backup-versus-multi-device-exchange)。真实 Vault 和需要保留的用户状态通过项目备份功能或加密介质私下转移。用户在新机按需登录 Orca、模型供应商和 GitHub。

## 私有交接包

从旧机用户专用的 `~/.local/state/mcbtodo-migration-20261130/` 复制 `mcbtodo-private-20261130.tar.zst` 与 `.sha256`，使用仅用户可读的目录或加密介质。包内 `mcbtodo-originals.bundle` 包含原分支、原 tag、早期 WIP 和后续证据的原始 SHA。`orca/` 包含项目专用事件、Run 和邮件导出。`originals/` 包含路线图和验收原文。`evidence/` 包含私有回放原件。

```sh
umask 077
sha256sum -c mcbtodo-private-20261130.tar.zst.sha256
mkdir -m 700 mcbtodo-private
tar --zstd -xf mcbtodo-private-20261130.tar.zst -C mcbtodo-private
(cd mcbtodo-private && sha256sum -c SHA256SUMS)
repo_bundle="$PWD/mcbtodo-private/mcbtodo-originals.bundle"
git init --initial-branch=migration-restore mcbtodo-originals
git -C mcbtodo-originals bundle verify "$repo_bundle"
git -C mcbtodo-originals fetch "$repo_bundle" \
  'refs/heads/*:refs/heads/*' 'refs/tags/*:refs/tags/*' \
  'refs/mcbtodo-migration/*:refs/mcbtodo-migration/*'
```

在独立恢复目录检查 `refs.json` 的 `snapshot_oid`，或者选 `refs/mcbtodo-migration/preserve/` 下的较早快照。`SNAP^1` 是原 HEAD。有第二父提交时，`SNAP^2` 的树是原 staged 内容。快照最终树含 tracked 与捕获的 untracked 文件。

```sh
# 在专门用于恢复的仓库运行，SNAP 填写所需完整原始快照 SHA
git switch --detach "$SNAP"
git reset --soft "$SNAP^1"
if git rev-parse --verify --quiet "$SNAP^2" >/dev/null; then
  git read-tree "$SNAP^2"
else
  git read-tree "$SNAP^1"
fi
git status --short
```

此时工作区保留快照的最终树，索引保留原 staged 树。可逐路径对照私有 `inventory/capture-*.json`。工作树状态、临时索引树和原有 Git SHA 核对均使用同一时点快照。本次 `git stash list` 为空。已有 detached 工具树路径缺失，其 HEAD `86e9c9c7e96fa304e791ea66312d503683d7634d` 可从 `v0.1.0` 检出。
