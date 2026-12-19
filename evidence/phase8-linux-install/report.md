# Linux 安装、升级与卸载验收

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-linux-install)。当前复测见[工程手册](../../docs/engineering.md)。

本次记录对应 #67 和 Phase 8 `task_d3216b17adf6`。2026-11-30 在 Omarchy
Linux AArch64（内核 `7.3.6-16-omarchy`，Cargo/Rust `1.100.0`，systemd `262.2`，
Bubblewrap `0.13.1`，Nushell `0.117.0`）复跑。产品源码固定于
`8518291289b79f4d3c6bf3c532b9f57cc331598a`，旧制品取自 Phase 0
`a429008d03c11e425aaf3b9b6039a5a93baa5244`。两个版本均为 `0.1.0`，两次
原生 release 构建和打包均退出 `0`。安装回放器提交为
`d402e12f61f3aa1b1eeed6de65d067c8a85c19ad`，归档 smoke 路径修正提交为
`61ec1865154438622d6c91e1c0ee489d08d8a3ad`，原始证据提交为
`e8c99f8273fce75d06fb7e35ff22886d224c3229`。

## 安装验收

| 场景 | 结果 |
| --- | --- |
| 原生归档 | 用 CI 的 release 构建命令及 `cargo xtask package` 生成两份 AArch64 归档。SHA-256 sidecar 校验通过。解包后精确匹配文件清单，校验三个 ELF、权限、`LICENSE` 和 systemd 用户单元。临时 `PATH` 上的 CLI 可初始化、校验 Vault，并通过独立 socket 读取大纲。Worker 在空输入下正确退出 `1`。 |
| 全新 Cargo 安装 | 从固定候选源码分别以 `cargo install --offline --locked --root … --path apps/<bin>` 安装三个程序。三条命令退出 `0`，PATH、Cargo 登记项和 `bin/` 文件一致。新的 HOME 中 `mcbtodo init` 和 `validate` 退出 `0`。 |
| 重复 Cargo 安装 | 重复安装 Phase 0 退出 `0`，Cargo 忽略已经安装的三个包且二进制哈希相同。`mcbtodo init` 保留已编辑的配置，`install-service` 退出 `1` 并保留已编辑的用户单元。 |
| Phase 0 升级 | 停止回放启动的前台 Daemon 后，用文档中的 `--force` 同版本替换三份 Cargo 安装的二进制，均退出 `0`，三个哈希各自变化。重启前台 Daemon 后正常校验 Vault 并读取 socket 大纲、计时记录、等待中的工作流、步骤 trace 和 Markdown artifact。 |
| Cargo 卸载和重装 | `cargo uninstall --offline --root …` 退出 `0`，登记和三个可执行文件均移除，已生成的用户单元保留。重装退出 `0`，恢复升级后的三个二进制，重新读到相同的 Vault 和计时、工作流记录。 |
| 文件冲突 | 普通 `cargo install` 遇到同名非 Cargo 文件退出 `101`，夹具文件保留。无关的 prefix、HOME 和 `other.service` 哨兵，以及已编辑的 unit、配置和 Vault，在重复安装、升级、卸载和重装后逐文件 SHA-256 相同。 |
| 缺失 Worker | 用候选 `cargo xtask package` 处理仅有 CLI 和 Daemon 的输入，退出 `1`，缺失路径指向 `mcbtodo-worker`，输出归档不存在。 |

## 产品缺口与环境限制

- 文档中的普通 `tar -xzf` 在临时 prefix 内实际覆盖了同名的用户自有文件，退出
  `0`。目前有正式归档和解包步骤，缺少带冲突预检、安装所有权清单和受管升级及
  卸载的归档入口。可在后续接入具备这些能力的安装器或包管理器，再用真实入口重做
  冲突、失败回滚、重复安装及卸载。当前归档仅记录原生制品和临时解包结果。
- `mcbtodo-daemon install-service` 已验证生成正确的 `ExecStart` 和 `0644`
  用户单元。`uninstall-service` 是未知命令，退出 `2`。Cargo 卸载后该 unit
  指向已删除的程序，重装后恢复可执行目标。完整卸载入口需要在独立用户管理器中
  停用本程序服务，并按所有权处理单元，保留用户修改与 Vault。
- Bubblewrap 内的 PID、挂载、用户和网络命名空间与宿主不同，`/run` 和 `/sys`
  是临时挂载，检查了宿主管理器 socket 和会话 bus 路径在其中不可用。隔离后的
  `systemd --user` 退出 `1`，报 `Trying to run as user instance, but the
  system has not been booted with systemd.`。真实 systemd 启停、自启和
  `smoke-systemd` 留待可丢弃的已引导 Linux 环境。现有 `smoke-systemd` 会使用调用者
  的用户管理器，不适合在本次宿主会话调用。前台启动和停止仅覆盖回放启动的进程。
- 两个源码提交都没有精确匹配的发布 tag。标记来源和校验和来自本地固定 SHA，
  自定义 source archive、系统级写入、AUR/Nix 安装、x86_64 和最终候选 CI 均为后续项。

## 制品与数据摘要

| 文件或清单 | SHA-256 |
| --- | --- |
| Phase 0 `mcbtodo-linux-aarch64.tar.gz` | `8312bd6e703df40f97bfe91b9a8d706dd6bbcca10adbf494419dfbed00921ef6` |
| 基线 `mcbtodo-linux-aarch64.tar.gz` | `551bed582fc792ad77aa418bd4eee48c00a661aef0756c880a1555c8a32e3a57` |
| Vault 文件清单（相对 Vault 根路径） | `500a3c8fc2db3c47335d448bf43d9fad9ad51a45a051b2f814ab9adadcff1143` |
| 配置、Vault、用户单元和哨兵文件的合并清单 | `cdd3fb5ddd8c42951fb0eb3078752e75c79693f1aac7f8f9bf05cb4adbdc8666` |

`phase0/binaries.sha256` 与 `candidate/binaries.sha256` 对应打包时的三份
可执行文件。Cargo 单包安装的三份哈希分别记录在 `lifecycle/before.bins`
与 `lifecycle/after.bins`，与归档构建的哈希分开核对。
`lifecycle/` 保存各阶段的 SHA-256 清单和历史查询输出。旧制品产生了一次
计时会话，以及等待审批的工作流 `77000000-0000-4000-8000-000000000067`，
已完成步骤的 trace 和 artifact 均在升级与重装后逐字节相同。

## 命令日志和归档

- `all` 退出 `0`，其中隔离 systemd 前置探测退出 `1`。[原始安装回放](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-linux-install/raw/all.log)
- `verify` 退出 `0`。`bash -n`、`cargo xtask agent validate`、
  `cargo xtask check`（834 个测试）、示例 Vault 校验及从候选归档解出的二进制运行
  `cargo xtask smoke --bin-dir … --sandbox` 均退出 `0`。[原始验证](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-linux-install/raw/verify.log)
- 2026-11-29 的归档 smoke 等待 workflow 进入 `succeeded` 时超时并退出 `1`。
  2026-11-30 的首次验证在测试 stdio plugin 能力握手时发现插件可执行文件不受信任，
  验证退出 `1`。该测试在二进制旁编译探针，Worker 检查真实路径的所有祖先目录，
  `/tmp` 为 `1777`，未通过检查。移到隔离工作树内权限受保护的目录后复跑通过。
  [超时日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-linux-install/raw/verify-2026-11-29.log) · [路径检查失败日志](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-linux-install/raw/verify-world-writable-ancestor.log)
- 提交中保留原始日志及清单。可在原始证据目录运行 `sha256sum -c SHA256SUMS`。
  本地完整归档位于 `target/linux-install-replay/mcbtodo-linux-install-8518291-evidence.tar.gz`，
  旁边有 `.sha256` 校验文件。归档另含两份原生制品及生命周期历史输出。
  [证据清单](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/evidence/phase8-linux-install/raw/SHA256SUMS)

## 复跑

在含两个 Git 对象的隔离工作树执行。需要匹配源码 Rust 版本的本地工具链、填好的
Cargo registry 索引和 cache、Bash、GNU 常用命令、`file`、`jq`。`verify` 的
归档 smoke 另需 `bwrap`、`nu` 和 PTY 支持。

```sh
distro/release/replay-linux-install.sh all 8518291289b79f4d3c6bf3c532b9f57cc331598a
distro/release/replay-linux-install.sh verify 8518291289b79f4d3c6bf3c532b9f57cc331598a
```

`all` 依次执行 `prepare` 和 `exercise`。`prepare` 需要新的输出目录，
可先移走旧输出。只复跑安装场景时使用 `exercise`，复用已校验的归档；只复跑
归档 sandbox smoke 时使用 `smoke`。
输出在 `target/linux-install-replay/<SHA>/artifacts/`，含命令、退出码、
原生归档、归档校验和、构建期二进制清单、安装生命周期摘要和原始日志。传入正式候选的完整 SHA
可在相同脚本上复跑，Phase 0 继续用作对照。

回放用 `git archive` 提取跟踪源码，两个提交使用各自的 Cargo target 目录。
项目依赖缓存复制到回放目录，Cargo 以锁文件和离线模式运行。安装目标、HOME、
五个 XDG 目录、示例 Vault 副本和 `mcbtodo-daemon.sock` 均由每次回放创建。
测试正常访问时，脚本启动并回收自己创建的前台 Daemon 子进程。
systemd 诊断进入独立 PID、挂载、用户和网络命名空间，只读绑定 `/usr`，
用临时 `/run`、`/sys` 和私有 runtime/bus 路径。

## 正式 Phase 8 同 SHA 核对项

1. 固定最终候选全 SHA，在该提交重新生成归档、校验和和构建期文件清单。将本地日志、
   两个原生架构的例行 CI 和 release-preparation 证据绑定到该 SHA。
2. 比较实际制品、发行清单、`LICENSE`、用户单元和三份可执行文件的校验和。
   在 x86_64 和 AArch64 用最终归档重跑缺件、冲突、正常访问和 Worker smoke。
3. 在同一候选上重验全新安装、重复安装、Phase 0 到候选的版本替换、卸载及重装后的
   配置、Vault、计时与工作流历史。检查 Cargo 整体卸载后仍存在的用户单元。
4. 在可丢弃的已引导 Linux 虚拟机或具有独立 systemd 的容器内，确认私有 systemd
   用户管理器和 D-Bus，再运行 `systemctl --user daemon-reload`、
   `enable --now`、`restart`、`disable --now`、`is-active` 及 socket/readback
   验证，再以同 SHA 跑 `cargo xtask smoke-systemd`。若增加归档安装器和用户单元
   卸载入口，把新入口接入回放并重复碰撞和数据保留的断言。
