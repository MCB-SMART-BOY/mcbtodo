# Android 原生预览版迁移

正式工作台由 [mcbtodo Desktop 的 Android 宿主](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/tree/main/android)启动。本目录保留离线原生界面、独立测试版的迁出工具和两种安装方式共用的[迁移器](native/src/handoff.rs)。最低 Android 8.0，支持 ARM64 与 x86_64。迁移在本机进行，无需联网。

**请保留原应用和数据。** 卸载或清除应用数据会同时删除私有工作区、保留副本与未决请求。请预留原库、临时备份和校验副本所需空间。只安装与当前应用签名兼容、版本号更高的更新。若安装程序要求先卸载，请停止操作并核对来源。

| 当前安装 | 应用 ID | 迁移方式 |
| --- | --- | --- |
| [0.1.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.1.0)、[0.2.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.2.0)、[0.2.1](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/android-v0.2.1) | `io.github.mcbsmartboy.mcbtodo`，版本号 1、2、3 | 使用同包名的正式工作台覆盖安装，首次启动核对升级副本。无需先导出 |
| 原生测试包 | `io.github.mcbsmartboy.mcbtodo.preview`，历史版本号 3、4 | 同测试证书更新至迁出工具 0.3.0-migration.1，版本号 5，使用系统文件选择器迁出 |
| Desktop Lab | `io.github.mcbsmartboy.mcbtodo.desktop.lab` | 在原 Lab 完成待查请求核对，使用对应的 Lab 迁出更新。未处理完的 SDK 请求会阻止导出 |

## 公开版覆盖安装

1. 首次启动先找 `files/workspace` 和 `workspace.selected` 所选副本。旧契约交给核心在独立副本上升级。已是现行格式时通过经校验的备份恢复到新世代。旧库保留。
2. 核对来源、根编号、世代和工作数量。有未决请求时，请细读原文及回执结果。可选“稍后核对”，重启后继续。只有确认使用副本才会切换到 `files/.mcbtodo/vault`。原工作区发生新写入时，旧确认失效，重新打开可核对更新后的副本。
3. 回执匹配须同时满足请求编号、原始内容和游标、根、世代、原生 Android 身份以及根作用域。未查到回执或内容不符时，结果仍然未知。核对不会发送请求。请先检查实际任务，再决定是否手工补录。原请求保留在旧偏好和私有迁移记录中。
4. 工作区、偏好或迁移记录异常时，保留原文件，检查存储空间后重试。选择索引损坏或目标缺失时不会新建空库。迁移中断后重启会继续核对，已确认的副本可以完成切换。

## 从独立测试包迁入

**请在正式版新建工作区之前导入。** 各包的私有目录相互隔离。已有正式工作区时不能覆盖或合并。若设备上还有公开旧版，先保留它的同包升级路径。请分别保管不同工作区的导出文件。

1. 在 `.preview` 的“本机数据”选择“迁出到正式版（含待核对请求）”。即使旧库尚未升级或有未决请求，也可以迁出。在可信的私有位置新建文件。系统文件提供器可能会同步到云端。迁出文件是明文。
2. 应用按 `workspace.selected` 选择当前副本，保存切换记录、当前工作区的完整备份和单列的原始偏好 `pending`、`acknowledged`、`retired`。切换记录仅供追溯，其他副本的数据留在原应用中。导出程序先试恢复，再读回系统文件并比对 SHA-256。保存成功后记下摘要。
3. 在正式工作台首次启动时选择“导入工作区”，使用系统文件选择器选取原文件。逐项比对来源、摘要、任务数量和原请求。取消导入仅移除未启用的本机预览。确认后请复查清单并重启，验证离线修改仍然存在。
4. Lab 迁出使用同样的正式版导入入口。保留原 Lab 数据，等待新工作台核对成功后再决定后续处理。

### 原生界面与普通备份

原生界面仍支持新增、改名、完成、重开和筛选。写入结果不确定时点“核对回执”。即使原游标仍有效，也只读查询。可取消并继续保留未决状态，或明确选择“已核对并保留原请求”。归档前会再次核对，未查到回执的请求不会记作成功。历史原文可从“查看已核对的请求”打开。

“导出完整备份”生成普通核心备份，不包含设备偏好、未决请求、其他副本或待确认预览。可用“从备份恢复到新副本”试恢复、“继续上次核对”或“切回上一个工作区”。每次切换都需核对。要从普通备份迁到正式工作台，请先在原生预览版中恢复并选中，再使用专门的迁出入口。迁出文件多了独立的 `android-handoff.json`，两种文件不能混用。压缩或改写文件会导致校验失败。

两种 tar 均为未压缩的受限布局，最大 256 MiB、8192 个条目、24 层路径。跨包元数据最多 4 MiB，私有迁移记录最多 8 MiB。超限时保留原库和偏好，避免创建无法重新打开的记录。摘要可用于核对传输完整性，请只接受自己在可信设备上导出的文件。

在电脑上恢复**普通备份**时，先核对手机显示的摘要，停止修改源工作区。使用同一版本的核心 0.11.0，目标必须是新路径。详见[离线恢复](../../docs/migration.md)。

```sh
umask 077
sha256sum mcbtodo-android.tar
# 比对手机显示的 SHA-256 后再继续
trial=$(mktemp -d "$PWD/android-restore.XXXXXX")
mkdir "$trial/backup"
tar -xf mcbtodo-android.tar -C "$trial/backup"
mcbtodo backup --verify "$trial/backup"
mcbtodo restore "$trial/backup" "$trial/restored"
mcbtodo --vault "$trial/restored" workspace head
mcbtodo --vault "$trial/restored" next
mcbtodo --vault "$trial/restored" audit
```

## 接入与构建

宿主依赖 `mcbtodo-mobile = { path = "../android/native", default-features = false }`，通过 `mcbtodo_mobile::handoff::dispatch(files, request)` 调用。关闭 `native-ui` 可避免引入旧 Java JNI 入口。宿主提供应用私有的 `getFilesDir()` 和经 Android 读取的原始偏好，禁止记录原文或令牌到日志。

| 操作 | 输入和结果 |
| --- | --- |
| `prepare` | 必传 `pending` 字符串或显式 null，`has_history` 表示存在其他历史偏好。仅 `fresh` 可提示新建，`ready` 可直接打开，`review` 需展示完整 `message` |
| `confirm` | 传同样的偏好与上一步的 `token`。在与宿主共用的 `state/android-open.lock` 内重验，持久化批准后以不覆盖的原子重命名发布 |
| `import` | 先由系统文件选择器将完整文档放在 `files/workspace.in.tar`，传偏好并核对 `sha256`。已持久化的预览不再依赖这份临时输入 |
| `cancel` | 仅传 `token`，只允许取消未确认的跨包预览 |
| `review` | 读取留存的工作区选择、请求原文和核对结果 |
| `export_lab` | 由 Lab 宿主拦截未决 SDK 请求后调用，输出 `files/workspace.out.tar`。原生 `.preview` 使用自己的 `NativeBridge.dispatch` 与 `export_preview` |

应用升级检查与切换都不应调用 `Daily` 重放请求。确认记录和候选工作区先整体发布到 `files/.mcbtodo/android-handoff`，正式库一旦出现就不再创建替代目录。只在首次安装经用户明确选择后，由共用工作台负责空库初始化。

[Android 工作流](../../.github/workflows/android.yml) 使用 JDK 21、Gradle 9.9.4、SDK 37、Build Tools 37.0.0、NDK r30 和稳定版 Rust。配置 `ANDROID_HOME` 和两个 Rust 目标后，从本目录运行。

```sh
cargo fmt --manifest-path native/Cargo.toml --check
cargo clippy --locked --manifest-path native/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path native/Cargo.toml
cargo test --locked --manifest-path native/Cargo.toml --no-default-features --test handoff
gradle :app:assemblePreview :app:assembleDebug :app:assembleDebugAndroidTest :app:assembleRelease
```

`assemblePreview` 生成待签名的独立迁出更新。原生 `assembleRelease` 只保留用于旧界面回归。正式同包更新由 Desktop 的 Android 工程构建。使用 `apksigner verify --verbose --print-certs` 分别核对原包和签名后更新，再在专用设备验证覆盖安装。仅在两种架构上完成升级、回执、离线操作和恢复验收之后，才可退役原生界面。

## 复现三代历史和中断

从仓库根目录执行，使用本地受信任的历史标签。下面只生成合成数据，目标路径应为全新的私有临时目录。若在共享环境中运行，请先设定独立的 HOME 与构建目录。

```sh
set -eu
umask 077
trial=$(mktemp -d)
export CARGO_TARGET_DIR="$trial/target"
export MCB_ANDROID_FIXTURES="$trial"
export MCB_ANDROID_021_FIXTURE="$trial/fixture-0.2.1"
for version in 0.1.0 0.2.0 0.2.1; do
  mkdir "$trial/$version"
  git archive "android-v$version" | tar -xf - -C "$trial/$version"
  old="$trial/$version/apps/android/native"
  mkdir -p "$old/examples"
  cp apps/android/native/tests/fixtures/legacy_021.rs "$old/examples/fixture.rs"
  cargo build --locked --manifest-path "$old/Cargo.toml" --example fixture
  cp "$CARGO_TARGET_DIR/debug/examples/fixture" "$trial/fixture-$version"
done
export MCB_ANDROID_DEVICE_SAMPLES="$trial/samples"
cargo test --locked --manifest-path apps/android/native/Cargo.toml -- --include-ignored --skip no_space
```

六个 `版本-matched` 和 `版本-missing` 目录含 `files/workspace` 和 `shared_prefs/decisions.xml`。前者已写入第二条任务并模拟回复丢失，后者只保留原始请求。将样本用于隔离测试设备时，先由原 APK 读取，再用同证书的新 APK 覆盖。确认原文、工作区身份和回执后，离线重启两次并新增任务。独立测试包还应验证已选副本、导入取消、文件损坏与已有正式库的拒绝行为。

另有低空间回归。只在 Linux 私有 8 MiB tmpfs 中运行测试二进制，避免填充宿主磁盘。以下命令使用上面相同的构建目录和 bubblewrap。

```sh
bin=$(cargo test --locked --manifest-path apps/android/native/Cargo.toml --no-run \
  --test handoff --message-format=json | jq -r 'select(.target.name=="handoff" and .executable!=null) | .executable')
bwrap --unshare-all --die-with-parent --ro-bind /usr /usr --symlink usr/lib /lib \
  --symlink usr/bin /bin --proc /proc --dev /dev --ro-bind "$bin" /test \
  --size 8388608 --tmpfs /tmp --setenv TMPDIR /tmp --setenv HOME /tmp --chdir /tmp \
  /test --ignored --exact no_space_during_review_leaves_the_original_retryable
```
