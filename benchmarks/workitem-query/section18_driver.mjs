// Replayable §18 WorkItem benchmark driver for >=10,000 WorkItems.
// Measures:
//   1. Index/snapshot build (`Vault::load`)
//   2. Warm query on one already-built `Vault` snapshot
//   3. User-facing Daemon IPC query (`daemon_client::query_work_items`, socket + serialization)
//   4. User-facing CLI `--daemon` process (`mcbtodo query --daemon --json`)
// All writes/sockets/daemon state live in an isolated temporary HOME.
import { cpSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { createHash } from 'node:crypto';
import { deepStrictEqual, strictEqual } from 'node:assert';

const [
  binDirArg,
  benchExampleArg,
  datasetDirArg,
  outDirArg,
  timezone = 'Asia/Shanghai',
  asOf = '2027-02-05T02:00:00Z',
  buildSamples = '20',
  warmSamples = '100',
  ipcSamples = '50',
  cliSamples = '20',
] = process.argv.slice(2);

if (!binDirArg || !benchExampleArg || !datasetDirArg || !outDirArg) {
  console.error(
    'Usage: bun section18_driver.mjs <binDir> <benchExample> <datasetDir> <outDir> [tz] [asOf] [buildN] [warmN] [ipcN] [cliN]',
  );
  process.exit(2);
}

const binDir = resolve(binDirArg);
const benchExample = resolve(benchExampleArg);
const datasetDir = resolve(datasetDirArg);
const outDir = resolve(outDirArg);
mkdirSync(outDir, { recursive: true });

const mcbtodo = join(binDir, 'mcbtodo');
const daemonBin = join(binDir, 'mcbtodo-daemon');
const manifest = JSON.parse(readFileSync(join(datasetDir, 'manifest.json'), 'utf8'));

const scratch = mkdtempSync('/tmp/mcbtodo-s18-run-');

function sha256(str) {
  return createHash('sha256').update(str).digest('hex');
}

function summarize(nsList) {
  const sorted = [...nsList].sort((a, b) => a - b);
  const n = sorted.length;
  const ms = (v) => Number((v / 1e6).toFixed(3));
  const p50 = (sorted[Math.floor(n / 2)] + sorted[Math.floor((n - 1) / 2)]) / 2;
  const p95 = sorted[Math.ceil(n * 0.95) - 1];
  return {
    samples: n,
    min_ms: ms(sorted[0]),
    p50_ms: ms(p50),
    p95_ms: ms(p95),
    max_ms: ms(sorted[n - 1]),
  };
}

const HOT_QUERIES = [
  { name: 'preset_today', args: ['--preset', 'today'] },
  { name: 'preset_overdue', args: ['--preset', 'overdue'] },
  { name: 'preset_next', args: ['--preset', 'next'] },
  { name: 'preset_waiting', args: ['--preset', 'waiting'] },
  { name: 'preset_completed', args: ['--preset', 'completed'] },
  {
    name: 'project_harbor_open',
    args: [
      '--query-json',
      '{"version":1,"filter":{"op":"and","args":[{"op":"state","value":"open"},{"op":"project","test":{"op":"is","value":"2e12391d-28ea-5702-b331-378659871535"}}]},"sort":[{"by":"due","direction":"asc"},{"by":"priority","direction":"desc"}],"group_by":"status","limit":50}',
    ],
  },
  {
    name: 'text_search_needle',
    args: [
      '--query-json',
      '{"version":1,"filter":{"op":"text","value":"nwb-needle-07"},"sort":[{"by":"title","direction":"asc"}],"limit":50}',
    ],
  },
  {
    name: 'grouped_open_hot',
    args: [
      '--query-json',
      '{"version":1,"filter":{"op":"state","value":"open"},"sort":[{"by":"due","direction":"asc"},{"by":"priority","direction":"desc"}],"group_by":"status","limit":50}',
    ],
  },
];

try {
  const home = join(scratch, 'home');
  mkdirSync(home);
  const initRes = Bun.spawnSync([mcbtodo, 'init'], {
    env: { ...process.env, HOME: home },
    stdout: 'pipe',
    stderr: 'pipe',
  });
  strictEqual(initRes.exitCode, 0, initRes.stderr.toString());
  writeFileSync(join(home, '.config', 'mcbtodo', 'config.toml'), `timezone = "${timezone}"\n`);

  const defaultVault = join(home, '.mcbtodo', 'vault');
  cpSync(join(datasetDir, 'vault'), defaultVault, { recursive: true });

  // Start isolated release daemon against the 10,244-WorkItem default Vault
  const daemon = Bun.spawn([daemonBin], {
    env: { ...process.env, HOME: home },
    stdout: 'pipe',
    stderr: 'pipe',
  });
  const deadline = Date.now() + 30_000;
  let ready = false;
  while (Date.now() < deadline) {
    const probe = Bun.spawnSync(
      [mcbtodo, '--timezone', timezone, 'query', '--daemon', '--as-of', asOf, '--preset', 'today', '--json'],
      { env: { ...process.env, HOME: home }, stdout: 'pipe', stderr: 'pipe' },
    );
    if (probe.exitCode === 0) {
      ready = true;
      break;
    }
    await Bun.sleep(100);
  }
  if (!ready) {
    daemon.kill();
    throw new Error('Daemon did not become ready within 30s');
  }

  // Run Rust benchmark example for index_build + warm_query + ipc_query
  const rustRun = Bun.spawnSync(
    [benchExample, defaultVault, home, timezone, asOf, buildSamples, warmSamples, ipcSamples],
    { env: { ...process.env, HOME: home }, stdout: 'pipe', stderr: 'pipe' },
  );
  if (rustRun.exitCode !== 0) {
    daemon.kill();
    throw new Error(`bench_work_query_section18 failed:\n${rustRun.stderr.toString()}`);
  }
  const rustJsonl = rustRun.stdout.toString();
  writeFileSync(join(outDir, 'raw-rust-samples.jsonl'), rustJsonl);

  const parsed = rustJsonl.trim().split('\n').map(JSON.parse);
  const references = new Map();
  for (const row of parsed) {
    if (row.kind === 'reference') {
      references.set(row.query, row);
    }
  }

  // Verify text_search_needle UUID set SHA-256 against manifest
  const needleRef = references.get('text_search_needle');
  const needleIds = needleRef.page.groups.flatMap((g) => g.rows.map((r) => r.id));
  strictEqual(needleIds.length, 40);
  const needleSha = sha256([...needleIds].sort().map((id) => `${id}\n`).join(''));
  strictEqual(needleSha, manifest.selectors.text_sha256);

  // Measure CLI --daemon subprocesses
  const cliWarmups = 3;
  const cliCount = Number(cliSamples);
  const cliRaw = [];
  const cliSummaries = {};
  for (const hq of HOT_QUERIES) {
    const refPage = references.get(hq.name).page;
    const nsList = [];
    for (let i = 0; i < cliWarmups + cliCount; i++) {
      const t0 = process.hrtime.bigint();
      const res = Bun.spawnSync(
        [mcbtodo, '--timezone', timezone, 'query', '--daemon', '--as-of', asOf, ...hq.args, '--json'],
        { env: { ...process.env, HOME: home }, stdout: 'pipe', stderr: 'pipe' },
      );
      const ns = Number(process.hrtime.bigint() - t0);
      strictEqual(res.exitCode, 0, res.stderr.toString());
      const actual = JSON.parse(res.stdout.toString());
      deepStrictEqual(actual, refPage, `CLI --daemon mismatch for ${hq.name}`);
      const warmup = i < cliWarmups;
      cliRaw.push({ kind: 'cli_daemon', query: hq.name, sample: i, warmup, ns });
      if (!warmup) nsList.push(ns);
    }
    cliSummaries[hq.name] = summarize(nsList);
  }
  writeFileSync(
    join(outDir, 'raw-cli-daemon-samples.jsonl'),
    cliRaw.map((r) => JSON.stringify(r)).join('\n') + '\n',
  );

  daemon.kill('SIGTERM');
  await daemon.exited;

  const indexSummary = parsed.find((r) => r.kind === 'index_build_summary');
  const querySummaries = parsed
    .filter((r) => r.kind === 'query_summary')
    .map((qs) => {
      const refRow = references.get(qs.query);
      const canonical = JSON.stringify(refRow.page);
      return {
        ...qs,
        page_sha256: sha256(canonical),
        cli_daemon: cliSummaries[qs.query],
      };
    });

  const summary = {
    timestamp: new Date().toISOString(),
    dataset: {
      seed: manifest.seed,
      total_work_items: indexSummary.total_work_items,
      normalized_tree_sha256: manifest.normalized_tree_sha256,
      work_items_uuid_sha256: manifest.uuid_sets.work_items.sha256,
      needle_uuid_sha256: needleSha,
    },
    clock: { timezone, as_of: asOf },
    index_build: indexSummary.stats,
    queries: querySummaries,
  };
  writeFileSync(join(outDir, 'summary.json'), JSON.stringify(summary, null, 2) + '\n');
  console.log(JSON.stringify(summary, null, 2));
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
