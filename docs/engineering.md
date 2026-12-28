# 如何验证一次修改

根目录的 [rust-toolchain.toml](../rust-toolchain.toml) 选择 stable 通道和格式、静态检查组件。工作区统一跟随最新 stable。保留每个工作区各自的 `Cargo.lock`。两个仓库共用命令习惯，各自维护实现。Meros 检查关系身份、推导和通用执行，mcbtodo 检查工作意图、持久化、外部编辑与各客户端看到的事实。这里的版本指当前检出，历史结论及原始材料可从[场景索引](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/evidence/README.md)追溯。

在 Linux 上可将 `CARGO_TARGET_DIR` 和 `CARGO_BUILD_BUILD_DIR` 指向独立目录。用 `cargo xtask ci` 验证时，测试按 Cargo 返回的路径分别使用完整构建与最小特性构建的核心。若本机已装有 `/usr/lib/systemd/user/mcbtodo-daemon.service`，首次启动、选库和重连的 TUI 演练会用 Bubblewrap 隔离预装服务。演练只写临时主目录，工作流 Worker 仍按宿主环境验证运行依赖。

## 契约切换与只读评审

只评审[目标格式](vault-standard.md)时按[工作流](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/.agents/workflows/vault-design.md)核对反例与可观测结果。文档和智能体调整先验证实际路由、引用、所述命令与实施状态。运行 `cargo xtask agent validate` 检查注册表，`cargo xtask agent prepare --harness generic --workflow vault-design` 检查生成的评审上下文。

实施时每次只保留一条当前写入路径。对照输入、独立结果和故障恢复先于性能取舍。1.0 前允许破坏性变更，说明被移除的职责、现存数据的处置和拒绝条件。记录可以证明的边界，不能把历史编号、协议标记或临时输入识别写成长期支持矩阵。

## 从故障选入口

以下维护命令从完整 Git 检出的根目录启动。本地合成实验需要独立的开发终端，未设置 `MCB_SESSION` 和 `MCB_VAULT`，临时目录采用可写的短路径（Linux 上通常为 `/tmp`）。继承受托票据可能使测试连接错误的工作区，过长的路径可能无法创建 Unix 套接字。若当前正在处理受托工作，另开干净的开发环境，不要更改正在使用的会话。需要真实授权、用户服务或专用凭据的检查按各自说明执行。

```sh
cargo xtask list
cargo xtask quick
cargo xtask smoke --list
cargo xtask bench --list
```

| 问题 | 命令 | 成功条件 |
| --- | --- | --- |
| 修改是否破坏边界 | `cargo xtask quick` | 格式、[依赖边界](../xtask/tests/dependency_boundary.rs)、工程驱动、助手路由、编辑、映射与小图回归通过 |
| 独立客户端如何检查 | Linux 上运行 `cargo xtask check-clients` | SDK 示例、Android 原生桥接、GPUI 宿主和合成测试键盘各按独立清单与锁文件检查。只有测试键盘启用平台回调生成器的 `ime-fixture` 特性。真服务联调用 `cargo xtask smoke sdk`。签名校验、离线写入、前后台、旋转和冷启动见[Android 独立设备验收](android-device.md) |
| 是否可以评审 | `cargo xtask verify` | 工作区全目标 Clippy、测试及固定 Markdown 输入通过。Linux 另跑单根跨日和重启演练 |
| 不同构建会不会相互覆盖 | `cargo xtask ci` | Linux 要求隔离执行能力。在独立目标目录编译精简核心并测试关闭默认特性的服务库。再次核对默认核心摘要，直接运行原程序的 daily 与 MCP |
| 发行候选的核心归档能否使用 | `cargo xtask release-check --sandbox` | 在本机 Linux 核对程序、服务定义、许可和摘要，运行解包程序走完换机、工作流、失败恢复及沙箱演练 |
| 生成 Linux 核心和 SDK | `cargo xtask linux-dist --out-dir target/dist` | 在干净的核心版本标签上构建，核对包内服务、沙箱、SDK 源码与解包后的独立消费者，生成来源清单和摘要 |
| 核心系统包 | `cargo xtask core-packages --core-tag v0.12.0 --core-dir target/dist --out-dir target/system` | 使用与标签匹配的[核心归档、来源清单和校验文件](../distro/README.md#linux-组合包)，生成并解包验证 DEB 和 RPM |
| 生成 Linux 组合归档 | [双标签命令](../distro/README.md#linux-组合包) | 核对标签提交、架构、SDK、IPC、程序摘要与文件归属 |
| 准备 Cargo 包 | `cargo xtask crate-check` | 按[发行依赖要求](dependency-maintenance.md)准备干净检出，打包、解包编译并检查来源、元数据与许可。[发布工作流](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/.github/workflows/release-preparation.yml)加 `--publish-dry-run` 预演，不会上传。单独复查已有归档用 `cargo xtask verify-crate-packages` |

macOS 和 Windows 上的 `verify` 与 `ci` 运行各自支持的客户端、设置、离线读取与能力诊断检查，Linux 专属验收另行执行。

在 Linux 上，`cargo xtask ci` 的 `question_delivery` 用临时项目和合成进程核对发送、审批边界及恢复，不要求安装模型客户端。另一个目标 `installed_project` 分别检查 `/usr/bin/codex` 和 `/usr/bin/opencode`。找到哪一个就用该程序、临时主目录和本地回环应答实跑对应测试。缺失项逐个列出。已安装的程序启动失败或实际执行数不为一都会使检查失败。回环应答只验证本机集成，无法证明真实账号或在线服务可用。

在完整源码检出中运行。发布用精简源码包仅承诺构建。Linux 烟测默认使用 Cargo 报告的同版发行程序，支持自定义 `CARGO_TARGET_DIR`。显式指定 `--bin-dir DIR` 时记录摘要并跳过重新构建，当前核心演练只要求目录内有 `mcbtodo`。[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)使用 `MCB_RUNTIME_DIR` 选择核心。来源需要另行核实。套接字可连接仍不足以证明服务能处理日常请求，启动后还会执行一次 `next`。

### 在 Mac 上编译核心

请使用 Apple Silicon、macOS 27、Xcode 27 和 macOS 27 SDK。工作流使用 GitHub 的 `xcode-27` 原生运行器与 Rust stable。核对日志中的 `uname -m`、`sw_vers`、Xcode 和 SDK 版本，以及 Rust 主机 `aarch64-apple-darwin`。验收与打包都为核心程序设置 `MACOSX_DEPLOYMENT_TARGET=27.0`，并检查实际 Mach-O 的最低系统和 SDK。独立使用 Rust 客户端库时仍由调用项目选择部署目标。

在 Apple Silicon 上从仓库自行构建时，请仅为这条命令指定最低系统。以下两种方式任选其一。第一条在 Cargo 构建目录生成程序，第二条将程序装入临时目录，方便单独试用。两者都不生成正式发行包。

```sh
MACOSX_DEPLOYMENT_TARGET=27.0 cargo build --locked --release -p mcbtodo --bin mcbtodo
```

```sh
trial=$(mktemp -d) &&
  MACOSX_DEPLOYMENT_TARGET=27.0 cargo install --locked --path apps/mcbtodo --root "$trial" &&
  "$trial/bin/mcbtodo" --version
```

## Android 独立验收

根目录的 `cargo xtask check-clients` 可在没有 Android SDK 和设备的 Linux 主机上运行。它分别解析本机、ARM64 和 x86_64 Android 的 Cargo 依赖，确认只有独立测试键盘启用 `ime-fixture`，再运行各工作区的主机测试。

`cargo xtask quick` 检查 Git 跟踪的文件和未被忽略的新增文件，拒绝 Java 源码、Gradle 构建文件和预制 DEX。清单与 XML 资源继续使用 Android 平台格式。打包时由 Rust 生成最小平台回调，官方 SDK 工具仍可使用其所需的 JDK。

在 [Android 原生工作区](../apps/android/README.md) 的 `apps/android/native` 下运行 `cargo xtask verify`。有 Bubblewrap 时再运行 `cargo xtask low-space`，在独立的 8 MiB 文件系统检查写入失败和重试。

[设备验收](android-device.md)从空白模拟器和当前签名 GPUI 安装包开始，检查离线写入、窗口恢复、中文输入和同版备份回读。测试键盘只在专用模拟器中启用。

## 重构期间必须保住的行为

Linux 上的 `ci` 与 `release-check` 自动对当前构建和解包程序检查固定输入。要对照重构前后的行为，可另行运行[回放](../xtask/src/journeys/replay.rs)。只传可信的本机程序。相对路径从仓库根解析，基准程序保存在本次 Cargo 构建的输出路径以外。

```sh
cargo xtask replay --baseline /path/to/baseline/mcbtodo
cargo xtask replay --baseline /path/to/baseline/mcbtodo --candidate /path/to/candidate/mcbtodo
```

默认用 `--locked` 构建本次检出。指定候选程序时跳过核心构建，核对其版本与工作区一致。命令打印两个程序的 SHA-256，拒绝相同文件内容。两次演练分别在私有临时 HOME 里初始化，从 [Markdown 夹具](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/vault) 复制数据。先检查 `next`、`why` 与 `show`，再用过期修订完成任务，要求退出码 4、标准输出为空、诊断与阻塞关系正确。随后正常完成，检查下游解锁及服务重启后的状态。

投影使用[单独的夹具](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/projection-vault)和固定时刻 `2026-11-20T00:00:00Z`。两次导出的记录都必须逐字节匹配[完整样例](contracts/vectors/valid/complete-snapshot/)。当前清单必须完全一致。基准构建只允许导出器版本和按[投影契约](contracts/mcbtodo-projection-v1.md)重算的快照 ID 变化。

1. [日常闭环](../xtask/src/journeys/daily.rs)用空工作区创建 A → B → C，提案只预览，采纳后安排 A 并给 B 设截止日期。提交 B、A、B，回执按首次输入顺序列出 B、A，历史事件按依赖顺序写入 A、B，只有 C 解锁。通过真实 Bash 管道重复完成，再重启、备份校验、恢复到另一个 HOME。事件、修订、计划、排期与就绪集合必须一致，自动化保持暂停。
2. [小图对照](../crates/application/tests/completion.rs)核对汇合、分叉和批外未满足的前置。独立预期、冷加载、分页事件、投影版本分别检查。用[固定输入](../crates/application/tests/workspace_contracts.rs)区分项目过滤、路径冲突、周期规则与无效依赖。
3. [文件发布](../crates/vault/src/persistence/plan/publication/tests.rs)用子进程在提交及撤回中断，检验缺失暂存文件、外部第三版、重复恢复与字节复原。监听测试区分待消费事件与丢失事件。证据失效后必须回到完整核对，不能只验证响应耗时。
4. [Markdown 工作项迁移](migration.md)在 Unix 上用 `cargo test --locked -p mcbtodo --test cli reviewed_migration_rechecks_edits_replays_and_restores_the_batch` 复测。预览后改动第二份原件，整批必须拒绝。成功后倒序重试应复用回执，回滚遇到新的编辑必须停下，冲突解除后逐字节恢复两份原件。该用例只操作临时目录。

| Linux 演练 | 覆盖和额外条件 |
| --- | --- |
| `cargo xtask smoke resident` | 由 CLI 建空根，启动 Daemon，跨日、批量完成、重启、逐笔追赶、同键重试、撤回及独立重读。另用 `cargo xtask bench workspace-resident --samples 5` 测[分段成本](workspace-resident.md) |
| `cargo xtask smoke cluster` | [十机发布团队](scope-testing.md#十机发布团队)用 11 个系统账号经 TLS 回环和 QEMU 私网检查根管理权交接、跨 Scope 值班换人、双工作区撤权、重启重试与审计。需 ARM64 Linux，单独运行 |
| `cargo xtask smoke daily` | 上述跨进程闭环，临时 HOME，含真实 Bash 管道 |
| `cargo xtask smoke mcp` | [协议](../xtask/src/journeys/mcp.rs)与[共享计划](../xtask/src/journeys/plan.rs)，默认不调用其他客户端。可加 `--codex /usr/bin/codex` 实测工具发现与调用，无模型回合 |
| `cargo xtask smoke tui`、[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行) | 真实伪终端或 [Xvfb 窗口](https://github.com/MCB-SMART-BOY/mcbtodo-desktop/blob/main/docs/gui-daily.md#linux-窗口复测)。核对持久业务结果，不以截图变化代替业务断言 |
| `cargo xtask smoke overflow` | 使用独立 inotify 描述符证明真实队列溢出，开放与受管理两种模式都必须放弃不完整证据 |
| [复现任务创建中断与回执恢复](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/tests/fixtures/workflow-effect-receipts/README.md) | 在单独的 `effect-crash` 构建目录启用进程中断，逐点检查意图、工作项可见性和回执。与开发用程序隔离 |
| `cargo xtask smoke workspace --sandbox` | 需要 Bubblewrap、用户命名空间及工作流样例使用的 Bash、Nushell。systemd 用户会话另用 [smoke-systemd](../deploy/systemd/README.md) |

常规工程驱动只使用 Rust。产品工作流仍验证真实脚本，AUR 使用平台要求的 PKGBUILD。工具不要求 Python、Node 或 Bun。[文件检查](../xtask/tests/engineering.rs)逐路径列明例外。开发助手按[工作流和技能](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/.agents/README.md)读取必要上下文。项目里的用户数据与 Agent 授权独立于此目录。

## 哪些实验值得跑

通过 `cargo xtask bench <名称>` 选择一个决策。公共业务实验由 [Rust bench 目标](../crates/application/benches/runtime/workloads.rs)执行。需要私有故障点的测量保留在模块内，入口只选一个完整名称，未跑到指定测试或没有样本都会失败。常规测试禁止以本机毫秒数判断对错。

| 名称 | 要决定的事 | 主要对照 |
| --- | --- | --- |
| `dependencies`、`live-graph` | 改一条边的成本来自排序、发布还是响应 | [依赖更新](vault-stages.md#工作依赖的变化传播)覆盖应用、外部编辑和覆盖冲突。`live-graph` 单测适配器 |
| `workspace-resident`、`workspace-resident --cli` | 常驻与每次重开的差异，读者追赶是否重复计算 | [同一持有者的分段时钟](../crates/application/tests/workspace_resident.rs)与[真实 CLI](../xtask/src/journeys/resident.rs)分别核对。`workspace-commit` 保留独立的资源与撤回对照 |
| `workspace`、`workspace-stages` | 同一处修改经今日和日历查询后，重复成本在哪一层 | [真实 IPC](../xtask/src/workspace_bench.rs)成对计时和[应用内分段](../crates/application/benches/runtime/workspace.rs)，轮换首个读者。计数口径见[工作区复测](vault-stages.md#今日和日历共享的工作区) |
| [`work-query`](#分开测量工作项查询) | 应该减少加载、查询还是进程开销 | 在同一批原生工作项上核对结果、次序和分页，分开记录加载、热查询、服务往返和 CLI 耗时 |
| `daily`、`fan-in` | 冷读和宽图分页是否值得建索引 | 首次、热读、分页、依赖宽度 |
| `commands`、`refresh` | 何时可省写前扫描 | 已知本地写入、外部编辑、完整核对与增量检查 |
| `capture`、`record`、`recovery` | 哪些证据可以跨重启复用 | 目录及路径证据、变更记录、解析缓存与完整加载，见[阶段定义](vault-stages.md) |
| `completion`、`batch-stages`、`done-batch` | 应优化发布、投影还是进程管道 | 宽图增量、应用内批次与真实 CLI，核对最终解锁、历史、首次后续读取 |
| `publication` | 哪些同步在业务提交的关键路径上 | 单项、批量与普通计划，模式、目录数、首次响应和回执 |
| `commit-models` | 五种持久化方案能否减少同步等待 | 独立决议时间、完整投影、写入量、故障分类 |
| `workspace-commit --samples 5` | 文档修订、批量完成、重启和撤回分别受哪些工作量影响 | [单根业务基准](workspace-commit.md)，实际目录及 SQLite。强制校验回执、事件、历史修订、依赖顺序与最终状态 |
| `authority`、`authority-recovery` | 单根的持久历史、独立读者与恢复要付多少成本 | [连续写入、检查点、裁剪和进程退出](vault-authority.md)。独立原型，业务提交延迟另测 |
| `plan-recovery` | 决议后重开代价有多大 | 计划及完成，退出位置、文档数、事件库与重开各阶段 |
| `runtime`、`delivery`、`partitions` | 共享结果或独立并行是否值得 | 队列、消费者送达、两分区顺序与并行。三项输出 CSV，其余为 JSONL |

```sh
cargo xtask bench work-query --units 1024 --samples 5 > query.jsonl 2> query.log
cargo xtask bench done-batch --rounds 3 --sizes 4,16,64 > batch.jsonl 2> batch.log
cargo xtask bench partitions > partitions.csv 2> partitions.log
```

正式测量把输出放到检出目录外，记录 CPU、文件系统、并行负载、编译配置、基线提交、未提交差异及原始样本。先跑一轮核对语义，再交错多轮，冷启动和稳态分开报告。`done-batch` 在系统临时目录建库，可用 `TMPDIR` 指定目标卷。每行的 `statfs_type` 记录 Linux 返回的文件系统类型码，同一类型码可能对应多种驱动。计时包含直接管道与命令进程，另报首次读，排除准备、预热和校验。旧报告包含 Bash 启动，数值不可跨驱动归因。内存盘重载也不能外推物理冷启动。

新实验须说明哪个结果会改变设计。没有独立预期、没有决策用途或输入不可再现的实验退出常规入口，保留来源与最小复现。修改工作区观察或日历索引时，先检查单次业务变化的读取、解析、校验、展开和发送行数，再比较时间。

### 分开测量工作项查询

查询变快时，先排除少读了旧格式工作的可能。以下两段在 Linux 的完整源码检出根目录分别运行。第一段用 Bash、jq 和 PATH 中的 `mcbtodo` 0.12.0，读取[混合格式样例](https://github.com/MCB-SMART-BOY/mcbtodo/tree/v0.12.0/tests/fixtures/workitem-query)的临时副本。精简构建包不带 `tests/fixtures`。

```bash
(
  set -eu
  core=$(type -P mcbtodo)
  core=$(realpath -e "$core")
  sample=$(mktemp -d /tmp/mcb-items.XXXXXXXX)
  printf '副本和清单在 %s\n' "$sample"
  cp -R tests/fixtures/workitem-query/vault "$sample/vault"
  cd "$sample"
  list_sample_items() {
    env -i HOME="$sample" PATH=/usr/bin:/bin "$core" --vault "$sample/vault" \
      --timezone Asia/Shanghai vault list-work-items "$@"
  }
  list_sample_items > native.jsonl
  list_sample_items --all-schemas > all.jsonl
  jq -s 'length' native.jsonl
  jq -s 'group_by(.work_item.source) | map({source:.[0].work_item.source, rows:length})' all.jsonl
)
```

默认得到 11 条原生工作项。加 `--all-schemas` 后仍有 11 条 `native`，再加 3 条 `legacy_task` 和 2 条 `legacy_work_unit`。第 17 份文档是项目，不计入工作项。若第二次也只有 11 条，先检查是否带了选项。数量仍不符就查样例有无改动，换干净副本再试。

第二段用 stable Rust 构建当前检出的 release 程序。驱动另建临时 HOME、Markdown 库和本地服务，在 UTC 的 `2027-02-05T02:00:00Z` 比较六种查询。先用最小规模跑通一次。

```bash
(
  set -eu
  out=$(mktemp -d /tmp/mcb-timing.XXXXXXXX)
  printf '结果和日志在 %s\n' "$out"
  TMPDIR=/tmp cargo +stable xtask bench work-query --units 8 --samples 1 \
    > "$out/query.jsonl" 2> "$out/query.log"
  cat "$out/query.jsonl"
)
```

预热一轮后应输出 7 行 JSON。首行的 `kind` 是 `snapshot`，`ns` 是加载与建索引耗时。接下来的 `today`、`overdue`、`next`、`waiting`、`completed`、`search` 依次返回 2、2、4、2、2、2 条，`has_more` 均为 `false`。[校验程序](../crates/local/examples/bench_work_query_section18.rs)按[生成规则](../xtask/src/native_query.rs)推导预期顺序，再逐页比较三条路径。

`warm_ns` 计已载入快照上的查询，`ipc_ns` 计一次服务往返，`cli_ns` 计启动新进程执行 `query --daemon` 到收完输出。三项均为纳秒，范围有重叠，不相加。单轮只验证结果，不据此估算 P95 或 SQLite 工作台延迟。

若非零退出，请查看 `query.log`。`--units` 须在 8 到 100000 之间，`--samples` 至少为 1。若出现 `IPC mismatch` 或 `CLI mismatch`，先查对应查询与快照的差异，丢弃这次计时。

回查 §18 时，请用[原生数据清单](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/native-workitems/manifest.json)和[同一提交的查询驱动说明](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/workitem-query/README.md)。当时用上海时区、10,240 个原生项、4 个旧格式项和 5 个项目。当前把 `--units` 调到 10244 只会生成原生项。重建当时的读取验收还需[原记录](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/native-workitems/README.md)指定的 #34 归档补丁。没有补丁仍可核对清单，无法按原步骤还原候选程序。
