// bun scripts/bench-done-batch.mjs <release-bin-dir> [rounds=3] [sizes=4,16,64]
// Linux, Btrfs home directory. Only a private temporary HOME receives Vault writes.
import assert from "node:assert/strict";
import { accessSync, constants, mkdirSync, mkdtempSync, rmSync, statfsSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const [binDir, count = "3", list = "4,16,64"] = Bun.argv.slice(2);
assert(binDir, "Pass a directory containing mcb and mcbtodo-daemon");
const bin = resolve(binDir);
const cli = join(bin, "mcb");
const daemon = join(bin, "mcbtodo-daemon");
for (const path of [cli, daemon]) accessSync(path, constants.X_OK);
const rounds = Number(count);
assert(Number.isSafeInteger(rounds) && rounds > 0);
const sizes = list.split(",").map(Number);
assert(sizes.every(n => Number.isInteger(n) && n >= 1 && n <= 64));
assert.equal(statfsSync(homedir()).type, 0x9123683e, "Use a Btrfs HOME");
const lines = ids => ids.join("\n") + "\n";
const jsonRows = text => text.trim().split("\n").map(line => JSON.parse(line));

// Scramble UUID order so a numeric sort cannot stand in for a topological traversal.
const units = Array.from({ length: 1024 }, (_, i) =>
  "30000000-0000-4000-8000-" + ((i * 509) % 1024).toString().padStart(12, "0"));
const project = "10000000-0000-4000-8000-000000000001";
const task = "20000000-0000-4000-8000-000000000001";

function seed(home) {
  const root = join(home, ".mcbtodo/vault/projects/bench");
  const document = (path, kind, id, fields) => writeFileSync(join(root, path),
    lines(["---", "schema: mcbtodo." + kind + "/v1", "id: " + id, ...fields, "---", "", "# " + id]));
  for (const dir of ["tasks", "units"]) mkdirSync(join(root, dir), { recursive: true });
  document("project.md", "project", project, []);
  document("tasks/" + task + ".md", "task", task, ["project_id: " + project]);
  units.forEach((id, i) => document("units/" + id + ".md", "work-unit", id, [
    "project_id: " + project, "parent_task_id: " + task, "status: todo",
    "depends_on: [" + (units[i - 1] ?? "") + "]",
  ]));
}

const pipelines = {
  serial: 'mcb show --stdin --summary --ids | while IFS= read -r id; do mcb done "$id" --json || exit $?; done',
  batch: "mcb show --stdin --summary --ids | mcb done --stdin --json",
};

function verifyReceipts(mode, text, targets) {
  const receipts = jsonRows(text);
  const batch = mode === "batch";
  assert.equal(receipts.length, batch ? 1 : targets.length);
  receipts.forEach((row, i) => {
    assert.equal(row.schema, batch ? "mcb.done_batch/v1" : "mcb.done/v1");
    assert.equal(row.projection_updated, true);
    assert.deepEqual(row.unlocked.map(x => x.id), [units[batch ? targets.length : i + 1]]);
    if (!batch) assert.equal(row.completed, true);
  });
  const items = batch ? receipts[0].items : receipts;
  assert.deepEqual(items.map(x => x.id), targets);
  assert.equal(new Set(items.map(x => x.event_id)).size, targets.length);
  return new Map(items.map(x => [x.id, x]));
}

async function measure(home, size, mode) {
  const env = { HOME: home, TZ: "UTC", PATH: bin + ":/usr/bin:/bin" };
  const run = (cmd, input = "") => {
    const result = Bun.spawnSync(cmd, {
      cwd: home, env, stdin: Buffer.from(input), stdout: "pipe", stderr: "pipe", timeout: 60_000,
    });
    assert(result.success, cmd.join(" ") + "\n" + result.stderr.toString());
    return result.stdout.toString();
  };
  const mcb = (...args) => run([cli, ...args]);
  mcb("init");
  seed(home);
  const service = Bun.spawn([daemon], { cwd: home, env, stdin: "ignore", stdout: "ignore", stderr: "inherit" });
  try {
    const deadline = performance.now() + 15_000;
    while (!Bun.spawnSync([cli, "timer", "status"], { cwd: home, env, timeout: 2000 }).success) {
      assert(service.exitCode === null && performance.now() < deadline, "Daemon did not start");
      await Bun.sleep(10);
    }
    assert.equal(mcb("next", "--ids"), lines([units[0]]));
    const forward = units.slice(0, size);
    const targets = mode === "batch" ? forward.toReversed() : forward;
    const show = [cli, "show", "--stdin", "--summary", "--ids"];
    const input = lines(targets);
    assert.equal(run(show, input), input);
    const cmd = ["/bin/bash", "-o", "pipefail", "-c", pipelines[mode]];
    const start = performance.now();
    const text = run(cmd, input);
    const end = performance.now();
    const next = mcb("next", "--ids");
    const after = performance.now();
    assert.equal(next, lines([units[size]]));
    const changes = verifyReceipts(mode, text, targets);
    const query = run([cli, "show", "--stdin", "--json"], lines(forward));
    const pages = jsonRows(query);
    assert.deepEqual(pages.map(p => p.data.item.id), forward);
    for (const { schema, data } of pages) {
      assert.equal(schema, "mcb.daily/v1");
      assert.equal(data.item.status, "completed");
      assert.equal(data.revision, changes.get(data.item.id).revision);
    }
    const events = jsonRows(mcb("vault", "completion-events", "--after", "0"));
    assert.deepEqual(events.map(x => x.event.work_unit_id), forward);
    events.forEach(({ event, sequence, origin_device_id }, i) => {
      assert(sequence > (events[i - 1]?.sequence ?? 0));
      assert(origin_device_id && origin_device_id === events[0].origin_device_id);
      assert(event.event_id && event.event_id === changes.get(event.work_unit_id).event_id);
      assert.equal(event.previous_status, "todo");
    });
    assert.equal(mcb("vault", "completion-events", "--after", String(events.at(-1).sequence)), "");
    return { pipeline_ms: end - start, next_ms: after - end };
  } finally {
    service.kill();
    await service.exited;
  }
}

const median = data => {
  const sorted = data.toSorted((a, b) => a - b);
  return (sorted[Math.floor((data.length - 1) / 2)] + sorted[Math.floor(data.length / 2)]) / 2;
};
for (const size of sizes) {
  const samples = { serial: [], batch: [] };
  for (let round = 1; round <= rounds; round++) {
    for (const mode of round % 2 ? ["serial", "batch"] : ["batch", "serial"]) {
      const home = mkdtempSync(join(homedir(), ".mcb-done-"));
      try {
        const result = await measure(home, size, mode);
        samples[mode].push(result);
        console.log(JSON.stringify({ size, round, mode, ...result }));
      } finally {
        rmSync(home, { recursive: true, force: true });
      }
    }
  }
  const summary = {};
  for (const [mode, values] of Object.entries(samples)) {
    summary[mode] = {
      pipeline_ms: median(values.map(x => x.pipeline_ms)),
      next_ms: median(values.map(x => x.next_ms)),
    };
  }
  console.log(JSON.stringify({ size, rounds, median: summary,
    speedup: summary.serial.pipeline_ms / summary.batch.pipeline_ms }));
}
