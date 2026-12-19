# WorkItem query timing

> 此为历史记录，文中命令和原始文件对应[当时的目录](https://github.com/MCB-SMART-BOY/mcbtodo/tree/a839eff68a6ab2be8ecad1d21e32675549d347a5/benchmarks/workitem-query)。当前复测见[工程手册](../../docs/engineering.md)。

Build the release CLI and benchmark example. Run both samplers with the same
Vault, frozen clock, timezone and query file. For the large workload, generate
the item 11 fixture using its `generate.py` at baseline
`a429008d03c11e425aaf3b9b6039a5a93baa5244`. Its sorted relative path manifest
has SHA-256 `7321577d687245ac2ad47c18eea26c09b4050a252964e4629f9ac56189a98687`.
Pass it two fresh paths for the Vault and generation evidence. Use the copies
of `tests/fixtures/workitem-query/vault` for functional checks.

```sh
cargo build --locked --release -p mcbtodo -p mcbtodo-daemon
cargo build --locked --release -p mcbtodo-application --example warm_work_query
scratch=$(mktemp -d)
uv run /path/to/item-11/generate.py "$scratch/vault" "$scratch/generated"
mkdir "$scratch/run-home"
env HOME="$scratch/run-home" target/release/examples/warm_work_query \
  "$scratch/vault" benchmarks/workitem-query/query.json Asia/Shanghai \
  2022-06-15T09:00:00Z > "$scratch/warm.jsonl"
env HOME="$scratch/run-home" bun benchmarks/workitem-query/measure.mjs \
  "$PWD/target/release/mcbtodo" "$scratch/vault" benchmarks/workitem-query/query.json \
  Asia/Shanghai 2022-06-15T09:00:00Z "$scratch/warm.jsonl" "$scratch/process.jsonl"
```

The example times one validated load and 100 executions after five warmups.
Each execution scans the same installed index and includes sorting, grouping,
and compact serialization. The CLI test uses 20 fresh processes after three
warmups. It includes process launch, Vault loading, validation, and output
capture with a warmed OS file cache. Every CLI page must equal the reference
page from the example. Report median, nearest-rank P95 and maximum for each
sample set. Item 11 timed PTY launch to visible Outline, input to visible
response, and cached redraw. Those results provide workload context for three
other timing boundaries.

## §18 10,244-WorkItem benchmark (snapshot build, warm query, Daemon IPC, CLI)

To measure the deterministic §18 native WorkItem dataset (`benchmarks/native-workitems/generate.py`,
10,240 native WorkItems + 4 legacy controls + 5 Projects = 10,249 files) across
all three boundaries—snapshot/index build (`Vault::load`), warm queries on the
same built snapshot, and user-facing Daemon IPC / CLI `--daemon` queries—build
the release binaries and run `section18_driver.mjs`:

```sh
cargo build --locked --release -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
cargo build --locked --release -p mcbtodo-client --example bench_work_query_section18
scratch=$(mktemp -d)
uv run --no-project benchmarks/native-workitems/generate.py "$scratch/data"
bun benchmarks/workitem-query/section18_driver.mjs \
  target/release target/release/examples/bench_work_query_section18 \
  "$scratch/data" "$scratch/out" Asia/Shanghai 2027-02-05T02:00:00Z 20 100 50 20
```

The driver starts an isolated release `mcbtodo-daemon` in a temporary `HOME`,
measures 20 snapshot builds (3 warmups), 100 warm snapshot queries (5 warmups),
50 Daemon IPC roundtrips via `daemon_client::query_work_items` (5 warmups), and
20 `mcbtodo query --daemon --json` processes (3 warmups) across eight hot queries
(`today`, `overdue`, `next`, `waiting`, `completed`, `project_harbor_open`,
`text_search_needle`, and `grouped_open_hot`), verifying exact JSON equality
against the warm reference page and the manifest UUID digest on every sample.
