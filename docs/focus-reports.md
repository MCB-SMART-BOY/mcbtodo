# 我实际花了多少时间

本地 `mcbtodo serve` 保存计时记录。先在[默认工作区](daily-loop.md#准备默认工作区)查 `mcbtodo timer status`。已有计时在进行时，先决定是否结束它。

## 给一项工作计时

```sh
id=$(mcbtodo add 校对报告 --ids)
mcbtodo timer start --unit "$id"
mcbtodo timer status
```

中途休息用 `mcbtodo timer pause`，结束用 `mcbtodo timer stop`。报告里的工作编号是传给 `--unit` 的 UUID，用 `mcbtodo show "$id"` 可以回看工作。

## 选择统计区间

```sh
mcbtodo timer report
mcbtodo timer report --date 2026-12-18 --json
mcbtodo timer report --week --date 2026-12-18 --csv > focus-week.csv
mcbtodo timer report --from 2026-12-01 --to 2026-12-31
```

- 默认统计今天，用配置中的 IANA 时区。`--timezone Asia/Shanghai` 只为本次报告换时区。
- 一周从周一到周日。示例周报覆盖 14 日至 20 日，省略 `--date` 取本周。起止日都计入，范围最多 366 天。
- 跨午夜或暂停后继续的记录，全部时长都归到**开始那天**。23:50 开始、次日 00:10 结束且未暂停的计时，20 分钟全算前一天。
- 加 `--project 项目UUID` 按**当前项目归属**筛选。`--vault` 切换用于查询归属与估计的 Vault，计时历史仍取本机。无项目过滤时也会计入未关联工作和所选 Vault 中已找不到的工作。

## 读懂报告

每项工作一行，实际用时累加各次计时的秒数。当前 `estimated_minutes` 换算成秒，每行只计一次。差值为实际减估计，正数表示超时。缺少估计时差值留空。`Need review` 统计当前标为待复核的计时次数。

默认输出 Markdown。`--json` 和 `--csv` 二选一，`date` 与 `end_date` 表示首尾日期。CSV 先列 `total` 再列 `work_unit`，空字段表示缺值。

无过滤时总计取每日总秒数之和，按项目筛选时取入选行之和。逐日和逐项取整可能出现秒级差异。报告逐日读取，生成过程中若计时仍在变化，重新查询可能得到不同结果。
