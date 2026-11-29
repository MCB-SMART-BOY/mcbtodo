import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  appendFileSync, copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync,
  readFileSync, readdirSync, rmSync, writeFileSync,
} from "node:fs";
import { join, relative, resolve } from "node:path";

const here = import.meta.dir;
const repo = resolve(here, "../..");
const fixture = JSON.parse(readFileSync(join(here, "case.json"), "utf8"));
const output = resolve(process.argv[2] ?? `/tmp/case3-evidence-${process.pid}`);
mkdirSync(output);
const scratch = mkdtempSync("/tmp/c3-");
const source = join(scratch, "s");
const target = resolve(process.env.CASE3_TARGET_DIR ?? join(scratch, "build"));
const buildEnv = {
  ...process.env,
  CARGO_NET_OFFLINE: "true",
  CARGO_PROFILE_DEV_DEBUG: "0",
  CARGO_PROFILE_TEST_DEBUG: "0",
  CARGO_TARGET_DIR: target,
};
const cli = join(target, "debug/mcbtodo");
const daemon = join(target, "debug/mcbtodo-daemon");
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const text = (path) => readFileSync(path, "utf8");
const state = (home) => join(home, ".mcbtodo/state");
const vault = (home) => join(home, ".mcbtodo/vault");

function record(log, value) {
  appendFileSync(join(output, log), `${JSON.stringify(value)}\n`);
}

function run(log, argv, { cwd = repo, env = buildEnv, input, code = 0, binary = false } = {}) {
  const result = spawnSync(argv[0], argv.slice(1), {
    cwd, env, input, timeout: 180_000, maxBuffer: 24 * 1024 * 1024,
  });
  const stdout = result.stdout ?? Buffer.alloc(0);
  record(log, {
    argv, cwd, home: env === buildEnv ? undefined : env.HOME,
    stdin: Buffer.isBuffer(input) ? { bytes: input.length, sha256: sha256(input) } : input,
    exit: result.status, signal: result.signal, error: result.error?.message,
    stdout: binary ? { bytes: stdout.length, sha256: sha256(stdout) } : stdout.toString(),
    stderr: result.stderr?.toString(),
  });
  assert.ifError(result.error);
  assert.equal(result.status, code, `${argv.join(" ")}: ${result.stderr}\n${stdout}`);
  return binary ? stdout : stdout.toString();
}

function files(root, directory = root) {
  return readdirSync(directory, { withFileTypes: true }).sort((a, b) =>
    a.name < b.name ? -1 : Number(a.name > b.name)
  ).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return files(root, path);
    assert(entry.isFile(), `unexpected fixture path ${path}`);
    const bytes = readFileSync(path);
    return [{ path: relative(root, path), bytes: bytes.length, sha256: sha256(bytes) }];
  });
}

function manifest(home) {
  // Vault writer lock metadata is runtime state. Hash every fixture/business file.
  return files(vault(home)).filter((item) => item.path !== ".mcbtodo-vault.lock");
}

function isolated(home) {
  // Do not inherit desktop/session/systemd or provider state for the real processes.
  return { PATH: process.env.PATH, HOME: home, LANG: "C.UTF-8", TERM: "xterm", TZ: fixture.timezone };
}

function cliRun(log, home, args, options = {}) {
  return run(log, [cli, ...args], { env: isolated(home), ...options });
}

function makeHome(log, home, legacy = false) {
  mkdirSync(home, { mode: 0o700 });
  cliRun(log, home, ["init"]);
  writeFileSync(join(home, ".config/mcbtodo/config.toml"), `timezone = "${fixture.timezone}"\n`);
  cpSync(join(here, "vault"), vault(home), { recursive: true });
  if (legacy) cpSync(join(here, "legacy"), vault(home), { recursive: true });
  return home;
}

function mcp(log, home, name, args, error = false) {
  const input = `${JSON.stringify({
    jsonrpc: "2.0", id: 1, method: "tools/call",
    params: {
      name, arguments: args,
      _meta: { "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {} },
    },
  })}\n`;
  const response = JSON.parse(cliRun(log, home, ["mcp", "serve"], { input }));
  assert.equal(response.id, 1);
  assert.equal(Boolean(response.result.isError), error, JSON.stringify(response));
  return error ? response.result.content[0].text : response.result.structuredContent;
}

async function queryProduct(log, home, asOf) {
  const args = ["query", "--query-json", JSON.stringify(fixture.query), "--as-of", asOf, "--json"];
  const tasks = JSON.parse(cliRun(log, home, args));
  assert.deepEqual(mcp(log, home, "query_work_items", {
    query_json: JSON.stringify(fixture.query), as_of: asOf,
  }), tasks);
  const rows = tasks.groups.flatMap((group) => group.rows);
  assert.equal(rows.length, 1);
  const [item] = rows;
  assert.equal(item.id, fixture.targetId);
  assert.equal(item.source, "native");
  assert.equal(item.status, "todo");
  assert.equal(item.readiness.kind, "ready");
  assert.equal(item.estimated_minutes, fixture.minutes);
  assert.equal(item.revision, sha256(readFileSync(join(vault(home), "work-items/analysis.md"))));
  const calArgs = ["calendar", "--date", fixture.localDate, "--json"];
  const cal = JSON.parse(cliRun(log, home, calArgs));
  assert.deepEqual(mcp(log, home, "calendar_day", { date: fixture.localDate }).entries, cal);
  assert.equal(cal.length, 1);
  assert.equal(cal[0].id, fixture.busyEventId);
  assert.equal(cal[0].kind, "event");
  assert.equal(cal[0].busy, true);
  const proc = Bun.spawn([daemon], { env: isolated(home), stdout: "pipe", stderr: "pipe" });
  const logs = Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
  record(log, { argv: [daemon], home, lifecycle: "start" });
  try {
    const socket = join(state(home), "mcbtodo-daemon.sock");
    for (let attempt = 0; !existsSync(socket) && attempt < 100; attempt++) {
      assert.equal(proc.exitCode, null);
      await Bun.sleep(20);
    }
    assert(existsSync(socket), "daemon did not start its isolated socket");
    assert.deepEqual(JSON.parse(cliRun(log, home, [...args, "--daemon"])), tasks);
    assert.deepEqual(JSON.parse(cliRun(log, home, [...calArgs, "--daemon"])), cal);
  } finally {
    proc.kill("SIGTERM");
    const exit = await proc.exited;
    const [stdout, stderr] = await logs;
    record(log, { argv: [daemon], home, lifecycle: "SIGTERM", exit, signal: proc.signalCode, stdout, stderr });
  }
  return { item, calendar: cal[0] };
}

function shellArg(arg) {
  return `'${arg.replaceAll("'", "'\\''")}'`;
}

function approveLegacy(log, home, expectedExit = 0, approval = "apply") {
  return run(log, [
    "script", "-qefc",
    [cli, "proposal", "apply", fixture.legacyProposalId].map(shellArg).join(" "),
    "/dev/null",
  ], { env: isolated(home), input: `${approval}\n`, code: expectedExit });
}

function legacyControls(log, root, nativeRevision) {
  const operation = {
    work_unit_id: fixture.targetId, expected_revision: nativeRevision,
    start: fixture.slot[0], end: fixture.slot[1],
    availability: "busy", request_id: fixture.legacyProposalId,
  };
  const attempts = {};
  for (const variant of ["reject", "stale", "approve", "overlap"]) {
    const home = makeHome(log, join(root, `legacy-${variant}`), true);
    const before = manifest(home);
    const submit = (args, error) => mcp(log, home, "propose_create_time_block", args, error);
    assert.match(submit(operation, true), /Could not queue/);
    const legacy = mcp(log, home, "list_work_units", {}).work_units
      .find((row) => row.id === fixture.legacyUnitId);
    const legacyOp = { ...operation, work_unit_id: legacy.id, expected_revision: legacy.revision };
    const [command, id] = ["proposal", fixture.legacyProposalId];
    const show = () => JSON.parse(cliRun(log, home, [command, "show", id]));
    assert.equal(submit(legacyOp).proposal_id, id);
    assert.equal(submit(legacyOp).proposal_id, id);
    const listed = JSON.parse(cliRun(log, home, [command, "list"]));
    assert.equal(listed.length, 1);
    const pending = show();
    assert.equal(pending.id, id);
    assert.equal(pending.status, "pending");
    assert.equal(pending.expected_revision, legacy.revision);
    assert.equal(pending.operation.work_unit_id, fixture.legacyUnitId);
    assert.deepEqual([pending.operation.start, pending.operation.end], fixture.slot);
    assert.deepEqual(manifest(home), before);
    const unit = join(vault(home), "projects/control/units/control.md");
    if (variant === "reject") {
      assert.match(approveLegacy(log, home, 1, "no"), /proposal was not confirmed/);
      assert.equal(show().status, "pending");
      cliRun(log, home, [command, "reject", id]);
      assert.equal(show().status, "rejected");
      assert.deepEqual(manifest(home), before);
      attempts[variant] = { proposalState: "rejected", vault: before };
      continue;
    }
    if (variant === "stale") appendFileSync(unit, "\nEdited after review.\n");
    if (variant === "overlap") {
      copyFileSync(join(here, "changes/conflict.md"), join(vault(home), "calendar/conflict.md"));
      assert.equal(mcp(log, home, "list_work_units", {}).work_units[0].revision, legacy.revision);
    }
    const beforeApproval = manifest(home);
    if (variant === "stale") {
      assert.match(approveLegacy(log, home, 1), /stale|changed|revision/i);
      assert.deepEqual(manifest(home), beforeApproval);
      const review = show();
      assert.equal(review.status, "pending");
      attempts[variant] = { proposalState: review.status, vault: beforeApproval };
      continue;
    }
    assert.match(approveLegacy(log, home), /Applied proposal .* to document/);
    const after = manifest(home);
    const file = relative(vault(home), unit);
    assert.deepEqual(after.filter((row) => row.path !== file),
      beforeApproval.filter((row) => row.path !== file));
    assert.notDeepEqual(after, beforeApproval);
    assert.match(text(unit), /Retain this comment\./);
    assert.match(text(unit), /Retain this body\./);
    const applied = show();
    assert.equal(applied.status, "applied");
    assert.equal(applied.result_id, fixture.legacyUnitId);
    assert.match(cliRun(log, home, ["proposal", "apply", id]), /Applied proposal .* to document/);
    assert.deepEqual(manifest(home), after);
    const rows = JSON.parse(cliRun(log, home, ["calendar", "--date", fixture.localDate, "--json"]));
    const blocks = rows.filter((row) => row.kind === "time_block");
    assert.equal(blocks.length, 1);
    assert.equal(blocks[0].id, fixture.legacyUnitId);
    if (variant === "overlap") assert(rows.some((row) => row.id === fixture.conflictEventId && row.busy));
    attempts[variant] = { proposalState: applied.status, resultId: applied.result_id, blocks, vault: after };
  }
  return { nativeSubmissionRejected: true, identicalRequestReused: true, attempts };
}

async function rebuild(name) {
  const log = `${name}.jsonl`;
  const root = join(scratch, name);
  mkdirSync(root, { mode: 0o700 });
  copyFileSync(join(here, "case.json"), join(root, "case.json"));
  const inputs = {};
  for (const name of ["spring", "fall", "catch", "stale", "occupied", "ipc"]) {
    const home = makeHome(log, join(root, name));
    if (["spring", "fall", "catch"].includes(name)) {
      const revision = cliRun(log, home, ["workflow", "publish", join(here, "clock.yaml")]);
      assert.match(revision.trim(), /^[a-f0-9]{64}$/);
      writeFileSync(join(home, "revision"), revision);
    }
    if (name === "stale") appendFileSync(join(vault(home), "work-items/analysis.md"), "\nEdited after review.\n");
    if (name === "occupied") copyFileSync(join(here, "changes/conflict.md"), join(vault(home), "calendar/conflict.md"));
    inputs[name] = manifest(home);
  }
  const probe = run(log, [
    "cargo", "test", "--locked", "--offline", "-p", "mcbtodo-daemon",
    "runtime::case3_probe::case3_fixture_probe", "--", "--exact", "--nocapture",
  ], { cwd: source, env: { ...buildEnv, HOME: buildEnv.HOME, CASE3_ROOT: root } });
  assert.match(probe, /1 passed/);
  const observations = JSON.parse(probe.split("\n")
    .find((line) => line.startsWith("CASE3_OBSERVATIONS ")).slice("CASE3_OBSERVATIONS ".length));
  const asOf = observations.clock.spring.dueAt[1];
  assert.equal(asOf, fixture.asOf);
  const { item, calendar } = await queryProduct(log, join(root, "ipc"), asOf);
  assert.equal(item.revision, observations.planning.revision);
  const controls = legacyControls(log, root, item.revision);
  for (const [name, before] of Object.entries(inputs)) {
    assert.deepEqual(manifest(join(root, name)), before, `${name} Vault changed`);
  }
  return {
    baselineProductSha: fixture.productSha,
    occurrenceKey: [fixture.workspaceId, fixture.scheduleId, fixture.localDate],
    inputs,
    steps: [
      { step: 1, result: "runtime-clock", ...observations.clock },
      { step: 2, result: "product-query", task: item, asOf },
      { step: 3, result: "domain-via-fixture-projection", calendar, availability: observations.planning.availability },
      { step: 4, result: "candidate-only", candidate: observations.planning.candidate, expectedRevision: item.revision },
      { step: 5, result: "legacy-approval-control", ...controls },
      { step: 6, result: "domain-verification-only", ...observations.planning.verification },
    ],
  };
}

try {
  mkdirSync(source);
  const sha = run("build.jsonl", ["git", "rev-parse", "--verify", `${fixture.productSha}^{commit}`]).trim();
  assert.equal(sha, fixture.productSha);
  const archive = run("build.jsonl", ["git", "archive", sha], { binary: true });
  run("build.jsonl", ["tar", "-xf", "-", "-C", source], { input: archive });
  run("build.jsonl", ["cargo", "build", "--locked", "--offline", "-p", "mcbtodo", "-p", "mcbtodo-daemon"], { cwd: source });
  copyFileSync(join(here, "probe.rs"), join(source, "apps/mcbtodo-daemon/src/case3_probe.rs"));
  appendFileSync(join(source, "apps/mcbtodo-daemon/src/runtime.rs"),
    '\n#[cfg(test)]\n#[path = "case3_probe.rs"]\nmod case3_probe;\n');
  const a = await rebuild("a");
  const b = await rebuild("b");
  for (const [name, result] of [["a", a], ["b", b]]) {
    writeFileSync(join(output, `${name}.manifest.json`), `${JSON.stringify(result, null, 2)}\n`);
  }
  const first = readFileSync(join(output, "a.manifest.json"));
  const second = readFileSync(join(output, "b.manifest.json"));
  assert.deepEqual(first, second, "independent fixture manifests differ");
  const digest = sha256(first);
  console.log(`PASS two independent manifests match ${digest}`);
  console.log(`Pinned product ${sha}. Full logs and manifests in ${output}`);
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
