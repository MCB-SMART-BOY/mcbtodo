// Launch release CLI processes against the same Vault and query used by the warm runner.
import { readFileSync, writeFileSync } from 'node:fs';
import { deepStrictEqual, strictEqual } from 'node:assert';

const [binary, vault, queryFile, timezone, asOf, warmLog, out] = process.argv.slice(2);
const query = readFileSync(queryFile, 'utf8');
const warm = readFileSync(warmLog, 'utf8').trim().split('\n').map(JSON.parse);
const reference = warm.find(row => row.kind === 'reference').page;
const samples = [];
for (let i = 0; i < 23; i++) {
  const started = process.hrtime.bigint();
  const run = Bun.spawnSync([binary, '--vault', vault, '--timezone', timezone, 'query',
    '--as-of', asOf, '--query-json', query, '--json'], { stdout: 'pipe', stderr: 'pipe' });
  const ns = Number(process.hrtime.bigint() - started);
  samples.push({ kind: 'process', sample: i, warmup: i < 3, ns, exit: run.exitCode });
  writeFileSync(out, samples.map(row => JSON.stringify(row)).join('\n') + '\n');
  strictEqual(run.exitCode, 0, run.stderr.toString());
  deepStrictEqual(JSON.parse(run.stdout), reference);
}

for (const [kind, rows] of [['process', samples], ['warm_query', warm.filter(row => row.kind === 'warm_query')]]) {
  const ns = rows.filter(row => !row.warmup).map(row => row.ns).sort((a, b) => a - b);
  const ms = n => Number((n / 1e6).toFixed(3));
  const median = (ns[Math.floor(ns.length / 2)] + ns[Math.floor((ns.length - 1) / 2)]) / 2;
  console.log(JSON.stringify({ kind, samples: ns.length, median_ms: ms(median),
    p95_ms: ms(ns[Math.ceil(ns.length * 0.95) - 1]), max_ms: ms(ns.at(-1)) }));
}
