# WorkItem query timing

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
