# 单文件核心的运行和验证

本文记录单文件重构 P0、P1 的边界和本机观察。已发布的 0.6.0 仍使用旧布局，P1 时两种布局的版本输出可能相同。确认启动命令、实际路径和构建来源后再切换。数据格式、工作区协议、任务回执和 Worker 协议保持不变。后续 P2、P3 已更新共享协议，P5 使用独立的 [0.7.0 候选版本号](release-0.7.md)。另见 [SDK](client-sdk.md) 和 [独立桌面](https://github.com/MCB-SMART-BOY/mcbtodo-desktop)。

## 从用户入口看变化

| 原用途 | 开发树 | 行为 |
| --- | --- | --- |
| `mcb`、`mcbtodo` | `mcbtodo` | Cargo 和各发行包只提供完整命令名。使用短命令的脚本需要更新 |
| `mcbtodo-daemon` | `mcbtodo serve` | 前台运行，显式单根可用 `--vault PATH`。附着服务由客户端管理控制管道。原有登录服务名称、锁与套接字不变 |
| `mcbtodo-daemon install-service` | `mcbtodo service install` | 只安装用户单元，保留自定义文件和屏蔽设置。具名会话无权安装或启动所有者服务 |
| `mcbtodo-worker` | 由服务启动独立 Worker | 每个 Worker 进程只执行一次受监督的尝试，并发数仍由槽位限制。无需同目录辅助程序 |
| `mcb mcp serve` | `mcbtodo mcp serve` | 继续使用 stdio 和原工具授权，不启动工作区服务 |
| `mcbtodo-gui` | `mcbtodo-desktop` | 独立桌面。需要启动服务或维护工作区时只定位 `mcbtodo`，异目录用绝对 `MCB_RUNTIME_DIR` |

在 Linux 上运行以下命令，目录里即使没有旧助手也可完成日常查询和服务启动。下面的 HOME 只用于演练。服务在前台运行，结束后临时目录保留供检查。

```sh
cargo build --locked -p mcbtodo --release
core=$(realpath "${CARGO_TARGET_DIR:-target}/release/mcbtodo")
demo=$(mktemp -d)
env -i HOME="$demo" PATH=/usr/bin:/bin "$core" workspace init 示例
env -i HOME="$demo" PATH=/usr/bin:/bin "$core" serve
```

部署时先等待工作流收尾，停掉旧服务，按照[用户服务迁移步骤](../deploy/systemd/README.md)核对有效单元。磁盘文件已经更新并不意味着旧进程也已更新。若服务发现其安装镜像被替换，新的尝试会在执行前失败，需重启服务并核对工作流状态。结果未知的外部操作按[工作流说明](workflows.md)核查，禁止盲目重放。回退时保留最新数据与回执，同步恢复匹配的程序和单元。

## 如何保持执行边界

1. [入口](../apps/mcbtodo/src/main.rs)在普通 CLI 解析前识别两个内部角色。中继在进入私有 PID 命名空间并接管 FD 2 前不能写入诊断。角色参数不授予工作区权限。
2. [服务](../apps/mcbtodo-daemon/src/runtime.rs)核对安装路径与当前镜像的设备号和 inode，再通过 `/proc/self/exe` 启动[独立进程组](../apps/mcbtodo-daemon/src/worker_process.rs)。清空环境，只传受控 HOME、父 PID 和管道。执行器在读帧前绑定父进程死亡信号。只接受与 Prepare 相同身份的 Start。持久效果仍由原协调器裁决。
3. [Codex 启动器](../crates/execution/src/sandbox.rs)复核受信任安装位置，使用正在运行的 Worker 镜像解析依赖。宿主启动脚本将该镜像打开到 FD 5，交由 Bubblewrap 的 `--ro-bind-fd` 只读挂载。模型连接仍走专用描述符。该挂载不扩展到普通脚本和插件。主程序、临时目录与模型配置不会因此获得宿主工作区的访问授权。
4. [故障演练](../xtask/src/smoke/worker.rs)在私有目录中运行测试监督者和故意发错帧的对端。仅限 xtask 的隔离副本，检查程序名、标记和 HOME。生产服务没有可重定向 Worker 的环境变量。旧版助手名仅用于检测残留安装和显式跨版测试等用途。

## P0 和 P1 的对照

2026-12-20，Linux AArch64，Rust 1.100.1，Bubblewrap 0.13.1。P0 从干净的 `b21d9bd7f041c7600ec9ce17e6f2db5f9eb2cac6` 建立独立副本。P1 使用同一基线上的工作树。两侧都用默认特性和 Cargo release 配置。旧版通过 quick、resident、workspace 沙箱和 CLI 基准，新增单目标断言、服务入口与中继静默错误测试在旧版按预期失败。

| 未压缩可执行文件字节数 | P0 | P1 |
| --- | ---: | ---: |
| mcbtodo | 33,820,496 | 41,609,928 |
| mcb | 33,820,472 | 不提供 |
| mcbtodo-daemon | 23,261,016 | 并入核心 |
| mcbtodo-worker | 2,481,712 | 并入核心 |
| 合计，不含 GUI、共享库、链接及其他文件 | 93,383,696 | 41,609,928 |

合计缩小约 55.4%，单独核心比原长名 CLI 增大约 23.0%。这组数字只描述本机磁盘文件，不能据此推断进程常驻内存、部署包的压缩率或沙箱启动延迟。

使用 `taskset -c 15-19 cargo xtask bench workspace-resident --cli --samples 10` 对旧、新、新、旧各测一轮。每个版本每个场景 20 个观测。表内为每次独立 CLI 进程的耗时中位数，单位毫秒。热查询为同一查询第二次读取。每轮还核对解锁结果、游标和工作区状态。

| 工作项与模式 | 热查询 P0 → P1 | 完成 P0 → P1 | 完成后查询 P0 → P1 | 下一项 P0 → P1 |
| --- | ---: | ---: | ---: | ---: |
| 3 项，本地独占 | 4.530 → 4.288 | 5.084 → 4.379 | 4.647 → 4.136 | 4.424 → 4.330 |
| 3 项，服务在线 | 3.166 → 2.961 | 4.417 → 3.789 | 3.229 → 2.860 | 3.134 → 2.454 |
| 3,073 项，本地独占 | 17.010 → 16.946 | 16.702 → 17.068 | 16.688 → 16.755 | 17.159 → 17.241 |
| 3,073 项，服务在线 | 3.821 → 3.369 | 4.560 → 4.080 | 3.142 → 2.960 | 3.417 → 3.190 |

旧版构建位于临时文件系统，新版位于仓库目标目录，测试期间存在其他本机负载。结果仅作回归参照，不推断普遍加速。较大离线工作区的完成中位数增加约 0.37 毫秒，值得在同一存储和空闲环境复测。

## 如何复验

在[独立开发终端](engineering.md#从故障选入口)从完整仓库根目录按需逐项执行。创建任务时的进程中断和回执恢复另按[专用测试步骤](https://github.com/MCB-SMART-BOY/mcbtodo/blob/main/tests/fixtures/workflow-effect-receipts/README.md)运行。仅测试服务库时先 `cargo build --locked -p mcbtodo`，使库单测能启动相同 Cargo 配置下的真实核心。非图形产物数量由 [Cargo 元数据测试](../xtask/tests/dependency_boundary.rs)约束。单独构建主程序、精简构建和崩溃注入构建使用不同的目标目录。Cargo 包检查要求干净检出。`release-check` 只演练核心，正式包按[切换指南](release-0.7.md#复验入口)从对应版本标签重新构建。

```sh
cargo xtask quick
cargo xtask verify
cargo xtask ci
cargo xtask release-check --sandbox
cargo xtask publish-plan
cargo xtask crate-check
```

额外验证仅有一个真实文件的安装。请在满足安装路径保护条件的目录下运行。Codex 演练要求真实、受信任的原生 Codex 程序和支持 `--ro-bind-fd` 的 Bubblewrap。模型使用本地固定响应，不调用外部模型服务。

```sh
target_dir=$(realpath "${CARGO_TARGET_DIR:-target}")
bin=$(mktemp -d "$target_dir/only-core.XXXXXXXX")
cp "$target_dir/release/mcbtodo" "$bin/"
cargo xtask smoke resident --bin-dir "$bin"
cargo xtask smoke workspace --sandbox --bin-dir "$bin"
cargo xtask smoke mcp --bin-dir "$bin"
cargo xtask smoke tui --bin-dir "$bin"
cargo xtask smoke shell --bin-dir "$bin"
cargo xtask smoke-systemd --bin-dir "$bin"
cargo xtask codex-probe --codex "$CODEX" --bin-dir "$bin"
```

`CODEX` 指向可信 Codex 可执行文件。systemd 演练使用临时用户单元，[桌面仓库的窗口回归](https://github.com/MCB-SMART-BOY/mcbtodo-desktop#集成测试与发行)使用隔离 X 显示。切勿把真实工作区作为故障测试夹具。

本机 `quick` 通过 148 项，`verify` 通过 1,602 项，`ci` 通过 1,655 项。后两组各有 13 项忽略。各组存在重复用例，应分开看。17 个 crate 通过离线打包与编译检查。隔离 Cargo 安装仅产生 `mcbtodo`，与沙箱演练使用的发行构建逐字节一致。

精简构建、实际 GUI 的 11 组场景、临时 systemd 服务、工作区沙箱、真实 Codex 离线流程、效果崩溃恢复，以及指定 P0 程序目录的历史工作流和 Vault 交接均通过。验证过明确拒绝旧 CLI 混装，以及服务启动后替换磁盘文件时不派发新效果。第一次从全局可写的 `/tmp` 测试 Codex 时新旧版本均未建立模型连接，改用受保护位置后新版通过，保留原信任策略。

未切换真实用户服务、迁移用户数据或发布。没有在其他 CPU 或非 Linux 系统执行原生安装，也未用真实模型服务进行联网验收。AUR 已发布配方和校验值继续对应旧版，候选模板留待下一次正式发行。
