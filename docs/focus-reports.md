# 我实际花了多少时间

计时记录由对应库的本地服务保存。日常库先查 `mcbtodo timer status`。沿用[临时文件库](daily-loop.md#准备默认工作区)时，先恢复 `notes_home` 和两个函数，用 `notes_cli next` 核对工作，再查 `notes_cli timer status`。两个库都可能显示 `idle`，只看计时状态分不出库。下例只在练习库运行。在新的空目录操作，周报写到当前目录的 `focus-week.csv`。已有计时在进行时，先决定是否结束它。

## 给一项工作计时

```sh
id=$(notes_cli add 校对报告 --ids) &&
  notes_cli timer start --unit "$id" &&
  notes_cli timer status --json
```

核对 `state` 为 `running`，`session.work_unit_id` 与 `notes_cli show "$id"` 中的工作编号相同。普通状态行尾的编号是本次计时的 `session.id`。中途休息可用 `notes_cli timer pause`。若开始计时的应答不明，先查 `notes_cli timer status`，不要重复启动。完成时在原窗口结束计时，再查一次。

```sh
notes_cli timer stop
notes_cli timer status
```

结束后应为 `idle`，报告里的工作编号是传给 `--unit` 的 UUID。

## 选择统计区间

第一条查今天。后面三条演示固定日期，日期与刚才的计时不重合时，看不到那条记录。

```sh
notes_cli timer report
notes_cli timer report --date 2026-12-18 --json
notes_cli timer report --week --date 2026-12-18 --csv > focus-week.csv
notes_cli timer report --from 2026-12-01 --to 2026-12-31
```

- 默认统计今天，用配置中的 IANA 时区。`--timezone Asia/Shanghai` 只为本次报告换时区。
- 一周从周一到周日。示例周报覆盖 14 日至 20 日，省略 `--date` 取本周。起止日都计入，范围最多 366 天。
- 跨午夜或暂停后继续的记录，全部时长都归到**开始那天**。23:50 开始、次日 00:10 结束且未暂停的计时，20 分钟全算前一天。
- 加 `--project 项目UUID` 按**当前项目归属**筛选。`--vault` 切换用于查询归属与估计的 Vault，计时历史仍取本机。无项目过滤时也会计入未关联工作和所选 Vault 中已找不到的工作。

## 读懂报告

每项工作一行，实际用时累加各次计时的秒数。当前 `estimated_minutes` 换算成秒，每行只计一次。差值为实际减估计，正数表示超时。缺少估计时差值留空。`Need review` 统计当前标为待复核的计时次数。

默认输出 Markdown。`--json` 和 `--csv` 二选一，`date` 与 `end_date` 表示首尾日期。CSV 先列 `total` 再列 `work_unit`，空字段表示缺值。

无过滤时总计取每日总秒数之和，按项目筛选时取入选行之和。逐日和逐项取整可能出现秒级差异。报告逐日读取，生成过程中若计时仍在变化，重新查询可能得到不同结果。
