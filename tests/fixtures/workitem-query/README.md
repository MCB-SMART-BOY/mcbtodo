<a name="mixed-workitem-query-fixture"></a>
# 为什么两项同名工作总按同一次序出现

[样本库](vault/)含 17 份 Markdown 文件，混有 Task、WorkUnit 和原生 WorkItem。用同一个时刻查 `next`，两项 `Shared title` 同名、同优先级、同一天截止，最后由 UUID 决定顺序。这个例子检验跨类型筛选与排序，查询不会迁移文件。

## 先看一次真实查询

在完整 Git 检出的根目录运行。下面的 Linux 示例假定 [mcbtodo 0.12.0](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0) 在 PATH 中。它把样本复制到临时目录，显式指定库和时区，不连接常驻服务。

```sh
(
  set -eu
  demo=$(mktemp -d /tmp/mcb-query.XXXXXXXX)
  trap 'rm -rf -- "$demo"' EXIT
  cp -R tests/fixtures/workitem-query/vault "$demo/vault"
  env -u MCB_SESSION HOME="$demo" mcbtodo --vault "$demo/vault" \
    --timezone Asia/Shanghai query --preset next --as-of 2026-11-24T15:30:00Z --json
)
```

查看 `groups[0].rows` 的六个 `id`，末两位依次为 `0a → 08 → 01 → 09 → 0c → 0b`。若顺序不同，先核对输出的 `timezone` 和 `as_of`，再对照 [cases.json](cases.json) 中对应的一组。换算到上海是 11 月 24 日 23:30。固定时钟只改变判断时间，文件仍取自本次副本。

## 复测十组预期

仅需完整检出和 [Rust stable](../../../CONTRIBUTING.md#在本地运行)。在根目录运行下面的[应用层测试](../../../crates/application/tests/work_query.rs)，预期五项通过。其中 `presets_and_custom_grouping_match_fixture` 逐组核对十组有序 UUID，最后一组按 [grouped.json](grouped.json) 的全局上限取前五项再分组。

```sh
cargo test --locked -p mcbtodo-application --test work_query
```

字母 A 至 L 对应 UUID 末尾的十六进制 `01` 至 `0c`。

- J 比 H 早一天截止。H 在参考时刻恰好到期，一秒后才进入逾期清单。A 与 I 的排序由 UUID 决定。L 的截止时刻在上海已跨日，在 UTC 仍是同一天。没有截止时间的 K 排在最后。
- B 依赖已取消的 E，C 等待审核，D 已完成，F 已归档。G 到计划开始时刻才会进入 `next`。K 沿父链继承 A 的项目，I 未分配项目，A 和 K 共享标签 `研究`。
- 其他测试还覆盖文本匹配、纽约夏令时结束时的重复时刻，以及超出页面大小限制时整页拒绝。筛选规则见[查询指南](../../../docs/workitem-query.md)。

## 跨进程检查的范围

在 Linux **当前完整检出**的根目录运行。工具构建配套程序，复制两份临时库，对照 CLI、常驻服务、MCP 和伪终端。以下命令只为测试进程移除当前会话变量、选用短临时路径，避免继承个人票据或超出 Unix 套接字路径长度。使用已有程序时可另加 `--bin-dir "$bin"`，其中 `bin` 是已核实的程序目录。

```sh
env -u MCB_SESSION TMPDIR=/tmp cargo +stable xtask smoke-work-query
```

十组查询通过后，[编辑测试](../../../xtask/src/smoke/work_query/work_item_edit.rs)还会检查两条拒绝路径。直接操作外部库时可见 `unsupported key custom`。经过[常驻服务](../../../apps/mcbtodo-daemon/src/server/ipc.rs)时只应看到 `invalid Markdown update`，不会带回字段名。两边都应保留日期、草稿和原文件字节。后续还要通过断开、批量冲突、重审、恢复与跨筛选的隐藏项检查。以命令正常退出为准。

**复查历史时注意**，[v0.12.0 的测试代码](https://github.com/MCB-SMART-BOY/mcbtodo/blob/v0.12.0/xtask/src/smoke/work_query/work_item_edit.rs#L233)在两条路径上都等字段名，因此会在服务端拒绝后超时。保留失败画面，后续未执行的步骤不能计为通过。同样的等待也在提交 `412ece2` 重现。使用修正后的检出可以直接验证旧程序。Linux AArch64 的 [0.12.0 官方包](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.12.0)已通过该检查。把已核验的解压目录中 `usr/bin` 的绝对路径作为 `bin` 输入，再从**当前检出**运行以下命令。

```bash
(
  set -eu
  read -r -p 'usr/bin 的绝对路径 ' bin
  [[ $bin = /* && -x "$bin/mcbtodo" ]]
  "$bin/mcbtodo" --version
  env -u MCB_SESSION TMPDIR=/tmp cargo +stable xtask smoke-work-query --bin-dir "$bin"
)
```
