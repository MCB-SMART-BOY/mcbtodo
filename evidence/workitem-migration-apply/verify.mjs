import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { Database } from "bun:sqlite";
import {
  cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  readlinkSync, rmSync, unlinkSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

assert.equal(process.argv.length, 5, "Usage: bun verify.mjs PHASE1_FIXTURE BASELINE_BIN CANDIDATE_BIN");
const [fixture, baseline, candidate] = process.argv.slice(2).map((path) => resolve(path));
const manifest = JSON.parse(readFileSync(join(fixture, "manifest.json"), "utf8"));
const normal = manifest.normal_case;
const binding = normal.workflow;
const golden = JSON.parse(readFileSync(join(fixture, "history/observed.json"), "utf8"));
const temporary = mkdtempSync(join(tmpdir(), "mcbapply-"));
const home = join(temporary, "home");
const vaultAt = (root) => join(root, ".mcbtodo/vault");
const stateAt = (root) => join(root, ".mcbtodo/state");
const vault = vaultAt(home);
const ledger = ".mcbtodo-work-item-migrations";
const directory = (transaction, root = vault) => join(root, ledger, transaction);
const eventStore = (root) => join(root, ".mcbtodo-events.sqlite3");
const hash = (data) => createHash("sha256").update(data).digest("hex");
const sha = (path) => hash(readFileSync(path));
const text = (path) => readFileSync(path, "utf8");
const parseLines = (string) => string.trim().split("\n").filter(Boolean).map(JSON.parse);
const command = ["vault", "work-item"];
const workItemArgs = ["--timezone", manifest.timezone];

function env(root, binaries) {
  return {
    HOME: root, USERPROFILE: root,
    XDG_CONFIG_HOME: join(root, ".config"), XDG_RUNTIME_DIR: join(root, "runtime"),
    XDG_DATA_HOME: join(root, ".local/share"), TZ: "UTC", LANG: "C.UTF-8",
    DBUS_SESSION_BUS_ADDRESS: `unix:path=${join(root, "runtime/no-session-bus")}`,
    PATH: `${binaries}:${process.env.PATH}`,
  };
}

function run(argv, { root = home, binaries = candidate, status = 0, input, quiet = false } = {}) {
  const result = Bun.spawnSync(argv, {
    cwd: temporary, env: env(root, binaries), stdout: "pipe", stderr: "pipe",
    stdin: input === undefined ? "ignore" : Buffer.from(input), timeout: 30_000,
  });
  const stdout = result.stdout.toString();
  const stderr = result.stderr.toString();
  console.error(`$ ${JSON.stringify(argv)} [exit ${result.exitCode}]`);
  if (input) console.error(input.trimEnd());
  if (stdout && (!quiet || result.exitCode !== status)) console.error(stdout.trimEnd());
  if (stderr) console.error(stderr.trimEnd());
  assert.equal(result.exitCode, status);
  return { stdout, stderr };
}

function cli(args, options = {}) {
  return run([join(options.binaries ?? candidate, "mcbtodo"), ...args], options);
}

function tree(root, prefix = "") {
  const result = {};
  for (const name of readdirSync(join(root, prefix)).sort()) {
    const relative = join(prefix, name);
    const path = join(root, relative);
    const metadata = lstatSync(path);
    if (metadata.isDirectory()) {
      result[relative] = { directory: true };
      Object.assign(result, tree(root, relative));
    } else if (metadata.isSymbolicLink()) {
      result[relative] = { symlink: readlinkSync(path) };
    } else {
      assert(metadata.isFile(), path);
      result[relative] = { sha256: sha(path) };
    }
  }
  return result;
}

function stable(root, action, ignore = []) {
  const capture = () => {
    const inventory = tree(root);
    for (const path of ignore) delete inventory[path];
    return inventory;
  };
  const before = capture();
  const result = action();
  const after = capture();
  assert.deepEqual(after, before, root);
  console.error(`Tree ${root} SHA-256 before=${hash(JSON.stringify(before))} after=${hash(JSON.stringify(after))}`);
  return result;
}

function plan(name, { root, workspace = home, binaries } = {}) {
  const base = root ? ["--vault", root, ...workItemArgs] : workItemArgs;
  const path = join(temporary, `${name}.json`);
  const requested = [...base, ...command, "reviewed-migration-preview", "--json"];
  const report = cli(requested, { root: workspace, binaries }).stdout;
  writeFileSync(path, report);
  return { base, path, json: JSON.parse(report) };
}

function apply({ base, path }, ids, options) {
  return cli([...base, ...command, "migration-apply", "--plan", path, ...ids.flatMap((id) => ["--id", id])], options);
}

function recover(transaction, rollback, options) {
  return cli([...workItemArgs, ...command, "migration-recover", "--transaction", transaction,
    ...(rollback ? ["--rollback"] : [])], options);
}

function rejected(root, action, diagnostic, ignore) {
  const response = stable(root, action, ignore);
  assert.equal(response.stdout, "");
  assert.match(response.stderr, diagnostic);
}

function rows(root = home, binaries = candidate, checkMcp = false) {
  const options = { root, binaries, quiet: true };
  cli([...workItemArgs, "validate"], options);
  const items = parseLines(cli([...workItemArgs, "vault", "list-work-items", "--all-schemas"], options).stdout);
  const byId = Object.fromEntries(items.map((item) => [item.id, item]));
  assert.equal(items.length, Object.keys(byId).length, "each UUID must load exactly once");
  if (checkMcp) {
    const requests = [
      ["list_work_items", {}],
      ["get_work_item", { id: binding.bound_unit }],
    ].map(([name, arguments_], id) => JSON.stringify({
      jsonrpc: "2.0", id, method: "tools/call", params: {
        name, arguments: arguments_, _meta: {
          "io.modelcontextprotocol/protocolVersion": "2026-07-28",
          "io.modelcontextprotocol/clientCapabilities": {},
        },
      },
    }));
    const replies = parseLines(cli([...workItemArgs, "mcp", "serve"], {
      ...options, input: requests.join("\n") + "\n",
    }).stdout).map(({ result }) => result.structuredContent);
    assert.deepEqual(replies[0].work_items, items);
    assert.deepEqual(replies[1].work_item, byId[binding.bound_unit]);
    console.error(`Identical CLI/MCP WorkItems SHA-256 ${hash(JSON.stringify(items))}`);
  }
  return byId;
}

function querySemantics(byId) {
  return Object.fromEntries(Object.entries(byId).map(([id, row]) => {
    const { source_path, task_id, revision, work_item, ...summary } = row;
    const { source, field_capabilities, native_command_write, ...fields } = work_item;
    return [id, { ...summary, work_item: fields }];
  }));
}

function relativePaths(byId, root) {
  return Object.fromEntries(Object.entries(byId).map(([id, row]) => [
    id, { ...row, source_path: row.source_path.replace(`${vaultAt(root)}/`, "") },
  ]));
}

async function withDaemon(root, action, binaries = candidate) {
  const socket = join(stateAt(root), "mcbtodo-daemon.sock");
  assert(!existsSync(socket));
  const daemon = Bun.spawn([join(binaries, "mcbtodo-daemon")], {
    cwd: root, env: env(root, binaries), stdout: "pipe", stderr: "pipe",
  });
  const logs = Promise.all([new Response(daemon.stdout).text(), new Response(daemon.stderr).text()]);
  try {
    for (let attempt = 0; !existsSync(socket); attempt++) {
      assert(attempt < 120 && daemon.exitCode === null, "isolated daemon did not start");
      await Bun.sleep(50);
    }
    return await action();
  } finally {
    daemon.kill();
    console.error(`Isolated daemon [exit ${await daemon.exited}, signal ${daemon.signalCode}]`, ...(await logs));
    if (existsSync(socket) && lstatSync(socket).isSocket()) unlinkSync(socket);
  }
}

async function history(root = home) {
  const options = { root };
  const runtime = await withDaemon(root, () => ({
    run: JSON.parse(cli(["workflow", "inspect", binding.run_id], options).stdout),
    steps: golden.steps.map((_, index) => JSON.parse(cli(["workflow", "trace", binding.run_id, String(index)], options).stdout)),
    artifact: cli(["workflow", "artifact", binding.run_id, String(binding.evidence_step)], options).stdout,
  }));
  return {
    revision: sha(join(stateAt(root), "workflows/revisions", `${binding.revision}.json`)),
    journal: sha(eventStore(vaultAt(root))),
    ...runtime,
    events: parseLines(cli(["vault", "completion-events", "--after", "0"], options).stdout),
    proposal: JSON.parse(cli(["proposal", "show", binding.proposal_id], options).stdout),
    proposalBytes: sha(join(stateAt(root), "proposals", `${binding.proposal_id}.json`)),
  };
}

function migrated(result, reviewed, selected, before, root = vault) {
  const { transaction, state, items, already_settled } = JSON.parse(result.stdout);
  assert.equal(state, "committed");
  assert.deepEqual(items, [...selected].sort());
  assert.equal(already_settled, false);
  const archive = directory(transaction, root);
  assert.equal(JSON.parse(text(join(archive, "state.json"))), "committed");
  const receipt = JSON.parse(text(join(archive, "receipt.json")));
  for (const id of items) {
    const row = reviewed.json.items.find((item) => item.id === id);
    const old = join(archive, `${id}.v1.md`);
    const prepared = join(archive, `${id}.v2.md`);
    const target = join(root, row.proposed.path);
    assert(!existsSync(join(root, row.source.path)), row.source.path);
    assert.equal(sha(old), before[row.source.path].sha256);
    assert.deepEqual(readFileSync(target), readFileSync(prepared));
    assert.deepEqual(receipt.items.find((item) => item.id === id), {
      id, source: row.source.path, source_revision: sha(old), target_revision: sha(target),
    });
    const [, yaml, markdown] = text(target).match(/^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)([\s\S]*)$/);
    assert.deepEqual(Bun.YAML.parse(yaml), { schema: row.proposed.schema, ...row.proposed.fields });
    assert.equal(markdown, row.proposed.markdown);
  }
  const after = tree(root);
  for (const [path, digest] of Object.entries(before)) {
    if (path === ledger || path.startsWith(`${ledger}/`)) continue;
    if (reviewed.json.items.some((row) => items.includes(row.id) && row.source.path === path)) continue;
    assert.deepEqual(after[path], digest, path);
  }
  return transaction;
}

function fixtureVault(name, type = name) {
  const root = join(temporary, name);
  cpSync(join(fixture, "conflicts", type, "vault"), root, { recursive: true });
  return root;
}

function checkRejectedPlans() {
  const collision = manifest.conflicts["target-path-collision"];
  const occupied = fixtureVault("target-path-collision");
  const occupancyPlan = stable(occupied, () => plan("occupied", { root: occupied }));
  rejected(occupied, () => apply(occupancyPlan, [collision.id], { status: 1 }), /target_path_occupied/, [".mcbtodo-vault.lock"]);
  const stale = fixtureVault("stale", "target-path-collision");
  const target = join(stale, collision.occupied_path);
  const targetBytes = readFileSync(target);
  unlinkSync(target);
  const approved = stable(stale, () => plan("stale", { root: stale }));
  writeFileSync(target, targetBytes);
  rejected(stale, () => apply(approved, [collision.id], { status: 1 }), /target conflict/, [".mcbtodo-vault.lock"]);
  unlinkSync(target);
  const source = join(stale, approved.json.items[0].source.path);
  const original = text(source);
  writeFileSync(source, original + "\nNew draft\n");
  rejected(stale, () => apply(approved, [collision.id], { status: 1 }), /stale source revision/);
  writeFileSync(source, original);
  const changed = structuredClone(approved.json);
  changed.items[0].proposed.markdown += "Injected body";
  writeFileSync(approved.path, JSON.stringify(changed));
  rejected(stale, () => apply(approved, [collision.id], { status: 1 }), /plan is stale or changed/);
  writeFileSync(source, original.replace("\nschema:", "\nlegacy_extension: {unknown: true}\nschema:"));
  const unknown = plan("unknown", { root: stale });
  rejected(stale, () => apply(unknown, [collision.id], { status: 1 }), /unknown_field/);
  const recurring = fixtureVault("unmappable-recurrence");
  const recurrence = plan("recurrence", { root: recurring });
  rejected(recurring, () => apply(recurrence, [manifest.conflicts["unmappable-recurrence"].id], { status: 1 }),
    /unsupported_recurrence/, [".mcbtodo-vault.lock"]);
  const broken = fixtureVault("missing-dependency");
  rejected(broken, () => cli(["--vault", broken, ...workItemArgs, ...command, "reviewed-migration-preview", "--json"], { status: 1 }),
    /references missing WorkItem prerequisite/);
}

const schedule = "54000000-0000-4000-8000-000000000002";
function triggerProgress(root) {
  const copy = mkdtempSync(join(temporary, "progress-"));
  const source = join(stateAt(root), "workflow.sqlite3");
  const database = join(copy, "workflow.sqlite3");
  for (const suffix of ["", "-wal", "-shm"]) {
    if (existsSync(source + suffix)) cpSync(source + suffix, database + suffix);
  }
  using db = new Database(database, { readonly: true });
  return {
    rules: db.query("SELECT * FROM workflow_completion_rules WHERE schedule_id = ?").all(schedule),
    receipts: db.query("SELECT * FROM workflow_completion_receipts WHERE schedule_id = ?").all(schedule),
  };
}

async function checkTrigger() {
  const root = join(temporary, "trigger-home");
  cpSync(home, root, { recursive: true });
  const workspace = { root };
  const target = normal.core_apply_slice[0];
  const beforeCompletion = plan("trigger-before", { workspace: root });
  await withDaemon(root, () => {
    cli(["workflow", "schedule", "work-unit-completed", binding.revision, target, "--id", schedule], workspace);
    const held = apply(beforeCompletion, [target], { root, status: 1 });
    assert.match(held.stderr, /holds the daemon state lock/);
  });
  rejected(root, () => apply(beforeCompletion, [target], { root, status: 1 }), /would disable completion rule/);
  await withDaemon(root, async () => {
    cli(["vault", "complete", "--unit", target], workspace);
    for (let attempt = 0; attempt < 120; attempt++) {
      if (cli(["workflow", "runs"], { root, quiet: true }).stdout.includes(schedule)) return;
      await Bun.sleep(50);
    }
    assert.fail("completion trigger did not deliver");
  });
  const progress = triggerProgress(root);
  const reviewed = plan("trigger-after", { workspace: root });
  assert.equal(progress.rules[0].cursor, 2);
  assert.equal(progress.rules[0].work_unit_id, target);
  assert.equal(progress.receipts.length, 1);
  assert.equal(progress.receipts[0].event_id, reviewed.json.completion_journal[1].event.event_id);
  const before = tree(vaultAt(root));
  migrated(apply(reviewed, [target], workspace), reviewed, [target], before, vaultAt(root));
  assert.deepEqual(triggerProgress(root), progress);
  const bundle = join(temporary, "trigger-bundle");
  const restored = join(temporary, "trigger-restored");
  cli(["backup", bundle], workspace);
  cli(["restore", bundle, restored], workspace);
  mkdirSync(join(restored, "runtime"), { mode: 0o700 });
  assert.deepEqual(triggerProgress(restored), progress);
  await withDaemon(restored, () => {
    const run = JSON.parse(cli(["workflow", "inspect", progress.receipts[0].run_id], { root: restored }).stdout);
    assert.equal(run.schedule_id, schedule);
  });
  assert.deepEqual(triggerProgress(restored), progress);
  console.error(`PASS preserved completion delivery on daemon reopen and restore ${JSON.stringify(progress)}`);
}

try {
  run([process.execPath, join(fixture, "check.mjs"), "prepare", baseline, home], { root: temporary, binaries: baseline });
  const baselineRows = rows(home, baseline, true);
  assert.deepEqual(rows(home, candidate, true), baselineRows);
  const original = stable(home, () => plan("planning"));
  assert.equal(original.json.timezone, manifest.timezone);
  assert.deepEqual(stable(home, () => plan("planning-again")).json, original.json);
  const startingHistory = await history();
  assert.deepEqual(startingHistory.run, golden.succeeded);
  assert.deepEqual(startingHistory.steps, golden.steps);
  assert.equal(startingHistory.artifact, text(join(fixture, "history/artifact.txt")));
  assert.deepEqual(startingHistory.proposal, golden.proposal);
  await checkTrigger();
  const planning = normal.planning_apply_slice;
  const core = normal.core_apply_slice;
  const bound = binding.bound_unit;
  rejected(home, () => apply(original, [planning[0]], { status: 1 }), /legacy_reference_requires_review/);
  rejected(home, () => apply(original, [...core, bound], { status: 1 }), /Pending proposal/);
  const beforePlanning = tree(vault);
  const planTx = migrated(apply(original, planning), original, planning, beforePlanning);
  rejected(home, () => apply({ ...original, base: ["--timezone", "UTC"] }, planning, { status: 1 }),
    /plan is stale or changed/);
  const replay = stable(home, () => apply(original, [...planning].reverse()));
  assert.deepEqual(JSON.parse(replay.stdout), { transaction: planTx, state: "committed", items: [...planning].sort(), already_settled: true });
  assert.deepEqual(await history(), startingHistory);
  const corePlan = plan("core");
  const beforeCore = tree(vault);
  migrated(apply(corePlan, core), corePlan, core, beforeCore);
  assert.deepEqual(await history(), startingHistory);

  cli(["proposal", "reject", binding.proposal_id]);
  const rejectedHistory = await history();
  assert.equal(rejectedHistory.proposal.status, "rejected");
  const boundPlan = plan("bound");
  const pendingRoot = join(temporary, "pending");
  cpSync(vault, pendingRoot, { recursive: true });
  {
    using db = new Database(eventStore(pendingRoot));
    assert.equal(db.run("UPDATE work_unit_completions SET pending = 1 WHERE sequence = 1").changes, 1);
  }
  const pending = stable(pendingRoot, () => plan("pending", { root: pendingRoot }));
  rejected(pendingRoot, () => apply(pending, [bound], { status: 1 }), /pending_completion_in_vault/);
  const mismatchedRoot = join(temporary, "mismatched-event");
  cpSync(home, mismatchedRoot, { recursive: true });
  {
    using db = new Database(eventStore(vaultAt(mismatchedRoot)));
    assert.equal(db.run("UPDATE work_unit_completions SET event = json_set(event, '$.parent_task_id', ?) WHERE sequence = 1",
      planning[0]).changes, 1);
  }
  const mismatched = plan("mismatched-event", { workspace: mismatchedRoot });
  rejected(mismatchedRoot, () => apply(mismatched, [bound], { root: mismatchedRoot, status: 1 }),
    /does not match the recorded WorkUnit revision/);

  const workflow = join(stateAt(home), "workflow.sqlite3");
  const validWorkflow = readFileSync(workflow);
  {
    using db = new Database(workflow);
    const { artifact_hash } = db.query("SELECT artifact_hash FROM workflow_steps WHERE run_id = ? AND position = ?")
      .get(binding.run_id, binding.evidence_step);
    assert.equal(db.run("UPDATE workflow_artifacts SET data = zeroblob(length(data)) WHERE sha256 = ?", artifact_hash).changes, 1);
  }
  rejected(home, () => apply(boundPlan, [bound], { status: 1 }), /Evidence artifact digest mismatch/);
  writeFileSync(workflow, validWorkflow);
  const beforeBound = tree(vault);
  const boundTx = migrated(apply(boundPlan, [bound]), boundPlan, [bound], beforeBound);
  assert.deepEqual(await history(), rejectedHistory);
  assert.equal(rejectedHistory.events[0].event.work_unit_id, bound);
  assert.equal(rejectedHistory.events[0].event.project_id, normal.project);
  assert.equal(rejectedHistory.events[0].event.parent_task_id, normal.legacy_task);
  const upgraded = rows(home, candidate, true);
  assert.deepEqual(querySemantics(upgraded), querySemantics(baselineRows));

  const bundle = join(temporary, "bundle");
  const restored = join(temporary, "restored");
  cli(["backup", bundle]);
  cli(["restore", bundle, restored]);
  const expectedVault = tree(vault);
  delete expectedVault[".mcbtodo-vault.lock"];
  assert.deepEqual(tree(vaultAt(restored)), expectedVault);
  mkdirSync(join(restored, "runtime"), { mode: 0o700 });
  assert.deepEqual(relativePaths(rows(restored, candidate, true), restored), relativePaths(upgraded, home));
  assert.deepEqual(await history(restored), rejectedHistory);
  const rolledBack = JSON.parse(recover(boundTx, true, { root: restored }).stdout);
  assert.deepEqual(rolledBack, { transaction: boundTx, state: "rolled_back", items: [bound], already_settled: false });
  assert.deepEqual(JSON.parse(stable(restored, () => recover(boundTx, false, { root: restored })).stdout),
    { ...rolledBack, already_settled: true });
  assert.deepEqual(querySemantics(rows(restored, candidate, true)), querySemantics(baselineRows));
  assert.equal(sha(join(vaultAt(restored), manifest.history.bound_unit_path)), beforeBound[manifest.history.bound_unit_path].sha256);
  assert(!existsSync(join(vaultAt(restored), `work-items/${bound}.md`)));
  assert.deepEqual(await history(restored), rejectedHistory);
  const damaged = join(directory(boundTx, vaultAt(restored)), `${bound}.v1.md`);
  writeFileSync(damaged, "corrupt archive fixture");
  rejected(restored, () => recover(boundTx, false, { root: restored, status: 1 }), /archive digest mismatch/);
  const refusedBackup = join(temporary, "refused-backup");
  rejected(restored, () => cli(["backup", refusedBackup], { root: restored, status: 1 }), /archive digest mismatch/);
  assert(!existsSync(refusedBackup));
  checkRejectedPlans();
  console.error("PASS review/revision/target checks, lossless batch and history, replay, reopen, backup/restore and rollback");
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
