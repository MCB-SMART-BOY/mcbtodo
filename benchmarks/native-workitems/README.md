# §18 原生 WorkItem 性能数据集

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/native-workitems)。当前复测见[工程手册](../../docs/engineering.md)。

事项 #40 的 Schema v2 合成 Vault 包含 **10,240** 个原生 WorkItem、2 个 v1 Task、2 个 v1 WorkUnit 和 5 个 Project。数据生成和产品读取于 2026-11-25 在本地 Linux AArch64 验收。Phase 2/3/8 使用此数据集接入各自的联合候选。

## 固定版本

| 项目 | 值 |
| --- | --- |
| 基线 | `613fd5899b13124b5cbd05815e898be0de810d16` |
| #34 归档补丁 SHA-256 | `2577cf413e271a836d78b615176821db2bba8a0a61a3166bd56f114c21513e4d` |
| #34 验收 Git tree | `1fe9e74389d365e722a839d3df31d563686d0b98` |
| 本地还原的验收提交 | `978073c96bc15894d33d0eab735bc505ca93982d` |
| 数据树 SHA-256 | `8e7d8daa9e7fc7a8c9518815ffa25e7cbcf94472e5475275e75c22e63105046d` |
| 原生 UUID 集合 SHA-256 | `402ffa8dd8fa871214f2a12b79bb9d72d4aff8636f2ce2ee4d479ef0fc33cf06` |

`prepare.sh` 在临时 Git index 上从固定基线应用补丁，校验 Git tree，并使用脚本内固定的提交元数据重建本地提交。候选和基线各用独立的源码解包目录和 Cargo target。原始补丁及提交对象内容随本地证据归档。

## 定向复跑

从仓库根目录运行。`patch` 指向事项 #34 归档中的 `candidate.patch`。`evidence` 和它的 `read` 子目录由脚本新建。`--pty` 需要 Linux 和 `tmux`。两个 Vault、基线兼容副本、各自的应用 HOME 和 PTY socket 均位于临时目录。

```bash
patch=/absolute/path/to/issue-34/candidate.patch
evidence="$PWD/target/native-workitems-evidence-replay"
mkdir -p target
set -o pipefail

bash benchmarks/native-workitems/prepare.sh "$patch" "$evidence" 2>&1 \
  | tee "$evidence.prepare.log"
status=$?
printf 'prepare exit=%s\n' "$status" > "$evidence.prepare-status.txt"
test "$status" -eq 0 || exit "$status"

PYTHONDONTWRITEBYTECODE=1 uv run --no-project benchmarks/native-workitems/verify.py \
  --candidate "$evidence/mcbtodo-candidate" --baseline "$evidence/mcbtodo-baseline" \
  --evidence "$evidence/read" --pty 2>&1 | tee "$evidence/verify.log"
status=$?
printf 'verify exit=%s\n' "$status" > "$evidence/verify-status.txt"
test "$status" -eq 0 || exit "$status"

cp "$evidence.prepare.log" "$evidence.prepare-status.txt" "$evidence/"
tar --zstd --exclude='./build-baseline' --exclude='./build-candidate' \
  -cf "$evidence.tar.zst" -C "$evidence" .
```

需要为联合候选单独生成 Vault 时，运行以下命令。为每次写入测量生成一个新副本。

```bash
fixture_tmp=$(mktemp -d)
uv run --no-project benchmarks/native-workitems/generate.py "$fixture_tmp/data"
```

`data/vault/` 是输入，`data/inventory.jsonl` 按 UUID 保存每个文档的相对路径、schema 来源、源码 SHA-256、标题、层级和字段。`data/manifest.json` 应与仓库清单一致。UUID 使用固定种子和 UUIDv5。规范树按相对 POSIX 路径排序，每行写入 `路径<TAB>文件原始字节 SHA-256<LF>`，然后对连接后的字节取 SHA-256。UUID 集合按 UUID 排序，以每条一行的 ASCII 文本计算 SHA-256。两次隔离生成、全量谱系和字段检查由 `verify.py` 执行。详见 [manifest.json](https://github.com/MCB-SMART-BOY/mcbtodo/blob/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/native-workitems/manifest.json)。

2,560 组各包含一个根和三级后代。512 个根独立，2,048 个根归属于项目，子项继承项目。Harbor、Orchard、Mesa、Grove 分别包含 4,096、2,048、1,536、512 个原生项目成员，另有 2,048 个独立项。清单记录各范围的 UUID 集合摘要。8,320 条依赖全部指向同组内深度更低的项，保证无环。六种状态均有覆盖，6,827 项有估时，734 项有 `planned_time`，另有 735 条显式时间块。Legacy 项目的 v1 WorkUnit 对照包含 0 和 45 分钟估时。

## 产品读取验收

- 候选 release CLI 的 `validate` 成功。用 `vault list-work-items` 和 `vault list-work-items --all-schemas` 分别导出 10,240 和 10,244 条 JSONL，去重并逐个比较 UUID、源码 revision、层级、项目归属、依赖、就绪状态和投影字段。另用同一 release 可执行文件的 `mcp serve` 标准输入输出调用 `list_projects`，核对 5 个项目的 UUID、标题和 revision。两种投影的 UUID 并集覆盖全部 10,249 个文档，CLI `outline` 的 10,249 行也逐行核对标题、缩进和阻塞标记。
- 使用显式 `--vault` 走本地 `VaultQueries` 全量读取。CLI JSONL 每个 WorkItem 一行，无整结果行数上限。Daemon IPC 单帧为 64 KiB，Outline 发送紧凑的多个帧并以 `more=false` 结束。Phase 2/8 测量 IPC 时应等待末帧再断言完整结果。此处全量证明来自本地 release CLI 和 MCP 项目读取。
- 基线对完整 Vault 返回退出码 1，原因是 v2 的新增字段 `active_period`、`deadline`、`time_blocks`。兼容对照仅从原生文档移除这三个字段，保留相同 UUID、项目、状态、依赖、估时、`planned_time` 和旧版文件。两个 release CLI 在兼容副本上均导出相同的 10,244 个 UUID，兼容树 SHA-256 为 `8b665492b095ba92fd3d19c92d7f81cd1e1d7b9d27aae0e90587a7f8f5147806`。需要基线同输入比较时采用该兼容范围。

## Phase 2/3/8 查询与 PTY 选择

| 场景 | 固定输入和输出断言 |
| --- | --- |
| 全量列表、项目过滤 | 原生 10,240 条或混合 10,244 条，UUID 摘要见清单。原生 `project_id=2e12391d-28ea-5702-b331-378659871535` 命中 Harbor 的 4,096 条，`project_id=null` 命中独立项 2,048 条。当前 CLI 可从全量 JSONL 复核过滤结果，联合候选应在各自查询入口测量过滤。 |
| 文本搜索 | `nwb-needle-07` 恰好 40 个根。按现有 Picker 排序，首条 `nwb-needle-07 Root 0007`，末条 `nwb-needle-07 Root 2503`。命中 UUID 集合 SHA-256 为 `7936c2940c2a397358beb578bee724e377bee92f3d6fa65430161184710954a4`。 |
| 精确 UUID、深层后代、记录引用 | 用清单的 `anchor_id`、`deep_id` 调用 `vault list-work-items --id UUID`，每次 1 行。Anchor 的 Outline 深度为 1，最深后代为 4，均继承 Harbor。对 `child_id` 查询 `vault work-item-evidence --id UUID`，返回该源 revision、一个 Workflow Binding 和一个 `step_index=3` 的合成记录引用。 |
| 日期、跨月和忙闲 | `calendar --date 2027-01-31 --json` 得 3 条，`2027-02-01` 得 6 条。Anchor 的计划 `01-31 23:30 → 02-01 00:30` 以同一 UUID 出现在两天。2 月 1 日还有 Anchor 的活动期限、日期截止和 08:00 的空闲块，以及子项的两个忙碌块。以 UUID、种类和 occurrence 一起断言。 |
| 写后投影 | 在新副本读取 `anchor_id` 的 revision，使用联合候选的状态入口改为 `completed`。比对 Anchor 的 UUID、更新后的 revision 和 `[completed]`。`child_id` 初始为 `in_progress`，唯一未完成前置为 Anchor，随后应变为 `ready` 并移除阻塞标记。原清单提供写前对照。 |

真实 PTY 从 `tui --date 2027-01-31` 启动，固定 `Asia/Shanghai` 和 `110×52` 可视区。`verify.py --pty` 检查以下帧和进程退出码。

1. 首帧包含 `Month  2027-01-31` 和 `2 busy .`。输入 `:date 2027-02-01` 后包含 `Month  2027-02-01` 和 `3 busy !.`。
2. 输入 `:search nwb-needle-07` 后核对全部 40 个标题及顺序。按 Escape 后用 `:search <anchor_id>` 定位唯一标题。
3. 按 Enter 打开 Outline。所选行包含 `Fixture Focus Anchor 0006  [todo]  45 min  01-31 23:30 → 02-01 00:30`。输入 `:quit` 后应用退出码为 0。

CLI 每次调用都会重新加载 Vault。热查询应在对应联合候选已加载的工作区内测量。真实 PTY 的输入与预期帧可以复用，采样起止、预热、输出规模和缓存状态由联合候选的跑法记录。最终 P95、慢查询、候选渲染和写后投影耗时由 Phase 2/3/8 的测量给出。

## 本地证据

主机为 Linux AArch64，20 个逻辑 CPU（Cortex-X925/A725）、约 120 GiB 内存。工作树在 Btrfs，合成 Vault 在 tmpfs。工具链为 Rust/Cargo 1.100.0、uv 0.13.10、Python 3.11.18、Git 2.56.1、tmux 3.8。详细硬件、工具链、release 二进制摘要和退出码见本次运行的 `target/native-workitems-evidence/`。可归档路径为 `target/native-workitems-evidence.tar.zst`，内含 `read/inventory.jsonl`、实际产品输出、PTY 帧、命令日志和 `read/result.json`。
