import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import {
  cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  readlinkSync, realpathSync, rmSync, unlinkSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const fixture = import.meta.dir;
const readJSON = (path) => JSON.parse(readFileSync(path, "utf8"));
const manifest = readJSON(join(fixture, "manifest.json"));
const golden = readJSON(join(fixture, "history/observed.json"));
const revision = golden.waiting.revision;
const runId = golden.waiting.id;
const unitId = golden.completion.event.work_unit_id;
const proposalId = golden.proposal.id;
const digest = (data) => createHash("sha256").update(data).digest("hex");
const jsonLines = (text) => text.trim().split("\n").filter(Boolean).map((line) => JSON.parse(line));
const vaultAt = (fixtureHome) => join(fixtureHome, ".mcbtodo/vault");
const stateAt = (fixtureHome) => join(fixtureHome, ".mcbtodo/state");
const marker = ".workitem-phase1-fixture";
const trace = (...values) => console.error(...values);

function tree(root, directory = "") {
  const inventory = {};
  for (const entry of readdirSync(join(root, directory), { withFileTypes: true }).sort(
    (a, b) => a.name < b.name ? -1 : Number(a.name > b.name),
  )) {
    const path = join(directory, entry.name);
    const fullPath = join(root, path);
    if (entry.isDirectory()) {
      inventory[path] = { type: "directory" };
      Object.assign(inventory, tree(root, path));
    } else if (entry.isFile()) {
      inventory[path] = { sha256: digest(readFileSync(fullPath)) };
    } else if (entry.isSymbolicLink()) {
      inventory[path] = { symlink: readlinkSync(fullPath) };
    } else {
      throw new Error(`Unexpected file type in fixture: ${path}`);
    }
  }
  return inventory;
}

function envFor(fixtureHome, binaries) {
  return {
    HOME: fixtureHome,
    USERPROFILE: fixtureHome,
    XDG_CONFIG_HOME: join(fixtureHome, ".config"),
    XDG_DATA_HOME: join(fixtureHome, ".local/share"),
    XDG_RUNTIME_DIR: join(fixtureHome, "runtime"),
    DBUS_SESSION_BUS_ADDRESS: `unix:path=${join(fixtureHome, "runtime/no-session-bus")}`,
    PATH: `${binaries}:${process.env.PATH}`,
    LANG: "C.UTF-8",
    TZ: "UTC",
  };
}

function cli(binaries, fixtureHome, args, { input, expectedExit = 0, quiet = false } = {}) {
  const result = Bun.spawnSync([join(binaries, "mcbtodo"), ...args], {
    env: envFor(fixtureHome, binaries),
    cwd: fixtureHome,
    stdin: input === undefined ? "ignore" : Buffer.from(input),
    stdout: "pipe",
    stderr: "pipe",
    timeout: 20_000,
  });
  const stdout = result.stdout.toString();
  const stderr = result.stderr.toString();
  if (!quiet || result.exitCode !== expectedExit) {
    trace(`$ mcbtodo ${args.map(JSON.stringify).join(" ")} [exit ${result.exitCode}]`);
    if (input !== undefined) trace(`stdin:\n${input.trimEnd()}`);
    if (stdout) trace(`stdout:\n${stdout.trimEnd()}`);
    if (stderr) trace(`stderr:\n${stderr.trimEnd()}`);
  }
  assert.equal(result.exitCode, expectedExit, `mcbtodo ${args.join(" ")}: ${stderr}`);
  return { stdout, stderr };
}

async function withDaemon(binaries, fixtureHome, action) {
  assert.equal(readFileSync(join(fixtureHome, marker), "utf8"), manifest.source_commit);
  const socket = join(stateAt(fixtureHome), "mcbtodo-daemon.sock");
  assert(!existsSync(socket), `Fixture daemon socket already exists at ${socket}`);
  const daemon = Bun.spawn([join(binaries, "mcbtodo-daemon")], {
    env: envFor(fixtureHome, binaries), cwd: fixtureHome, stdout: "pipe", stderr: "pipe",
  });
  trace("$ mcbtodo-daemon [isolated process]");
  const logs = Promise.all([new Response(daemon.stdout).text(), new Response(daemon.stderr).text()]);
  try {
    for (let attempt = 0; !existsSync(socket); attempt++) {
      assert(attempt < 100 && daemon.exitCode === null, "Fixture daemon did not start");
      await Bun.sleep(50);
    }
    cli(binaries, fixtureHome, ["timer", "status"]);
    return await action();
  } finally {
    daemon.kill();
    const exit = await daemon.exited;
    if (existsSync(socket) && lstatSync(socket).isSocket()) unlinkSync(socket);
    const [stdout, stderr] = await logs;
    trace(`mcbtodo-daemon stopped [exit ${exit}, signal ${daemon.signalCode ?? "none"}]`);
    if (stdout) trace(`daemon stdout:\n${stdout.trimEnd()}`);
    if (stderr) trace(`daemon stderr:\n${stderr.trimEnd()}`);
  }
}

function mcp(binaries, fixtureHome, calls, options = {}) {
  const input = calls.map(([id, method, name, args]) => JSON.stringify({
    jsonrpc: "2.0", id, method, params: {
      _meta: {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
      },
      ...(name === undefined ? {} : { name, arguments: args }),
    },
  })).join("\n") + "\n";
  const replies = jsonLines(cli(binaries, fixtureHome, [...(options.args ?? []), "mcp", "serve"], { input }).stdout);
  assert.deepEqual(replies.map(({ id }) => id), calls.map(([id]) => id));
  return Object.fromEntries(replies.map(({ id, result, error }) => [id, result?.structuredContent ?? result ?? error]));
}

async function awaitState(binaries, fixtureHome, expected) {
  for (let attempt = 0; attempt < 100; attempt++) {
    const args = ["workflow", "inspect", runId];
    const value = JSON.parse(cli(binaries, fixtureHome, args, { quiet: true }).stdout);
    if (value.state === expected.state) {
      trace(`$ mcbtodo ${args.join(" ")} [exit 0]\nstdout:\n${JSON.stringify(value)}`);
      assert.deepEqual(value, expected);
      return;
    }
    assert(!["failed", "cancelled", "outcome_unknown", "succeeded"].includes(value.state), JSON.stringify(value));
    await Bun.sleep(50);
  }
  throw new Error(`Workflow did not reach ${expected.state}`);
}

async function prepare(binaries, fixtureHome, checkReadiness = false) {
  mkdirSync(fixtureHome);
  mkdirSync(join(fixtureHome, "runtime"), { mode: 0o700 });
  writeFileSync(join(fixtureHome, marker), manifest.source_commit);
  cli(binaries, fixtureHome, ["init"]);
  cpSync(join(fixture, "vault"), vaultAt(fixtureHome), { recursive: true });
  if (checkReadiness) {
    const seed = projections(binaries, fixtureHome);
    const readiness = manifest.normal_case.readiness_before_completion;
    assert.deepEqual(seed[readiness.ready].readiness, { kind: "ready" });
    for (const id of readiness.blocked) {
      assert.deepEqual(seed[id].readiness, { kind: "blocked", prerequisite_ids: [unitId] });
    }
    for (const id of readiness.not_applicable) {
      assert.deepEqual(seed[id].readiness, { kind: "not_applicable" });
    }
  } else {
    cli(binaries, fixtureHome, ["--timezone", manifest.timezone, "validate"]);
  }
  const publish = cli(binaries, fixtureHome, ["workflow", "publish", join(fixture, "history/graph.yaml")]);
  assert.equal(publish.stdout.trim(), revision);
  cli(binaries, fixtureHome, ["vault", "bind-workflow", "--unit", unitId, "--revision", revision]);
  await withDaemon(binaries, fixtureHome, async () => {
    cli(binaries, fixtureHome, ["workflow", "run", revision, "--run-id", runId]);
    await awaitState(binaries, fixtureHome, golden.waiting);
    cli(binaries, fixtureHome, ["workflow", "approve", runId, "review", "--review", golden.waiting.approval_review]);
    await awaitState(binaries, fixtureHome, golden.succeeded);
    cli(binaries, fixtureHome, ["vault", "complete", "--unit", unitId, "--evidence", `${runId}:5`]);
    const completed = readFileSync(join(vaultAt(fixtureHome), manifest.history.bound_unit_path));
    const reply = mcp(binaries, fixtureHome, [["proposal", "tools/call", "propose_set_deadline", {
      target_id: unitId, date: golden.proposal.operation.date, request_id: proposalId,
      expected_revision: digest(completed),
    }]]);
    assert.equal(reply.proposal.proposal_id, proposalId);
  });
}

function documents(root, inventory) {
  const items = {};
  const other = {};
  for (const [path, entry] of Object.entries(inventory)) {
    if (!entry.sha256) continue;
    const match = path.endsWith(".md") && readFileSync(join(root, path), "utf8")
      .match(/^---\r?\n([\s\S]*?)\r?\n---(\r?\n[\s\S]*|$)/);
    const metadata = match && Bun.YAML.parse(match[1]);
    if (!metadata || !manifest.item_schemas.includes(metadata.schema)) {
      if (path !== ".mcbtodo-vault.lock") other[path] = entry;
      continue;
    }
    const { id, schema, parent_task_id, ...fields } = metadata;
    assert(!Object.hasOwn(items, id), `Duplicate ${id} at ${path}`);
    if (parent_task_id !== undefined) {
      assert(!Object.hasOwn(fields, "parent_id"));
      fields.parent_id = parent_task_id;
    }
    items[id] = { path, schema, fields, markdown: match[2], sha256: entry.sha256 };
  }
  return { items, other };
}

function projections(binaries, fixtureHome) {
  const args = ["--timezone", manifest.timezone];
  cli(binaries, fixtureHome, [...args, "validate"]);
  const rows = jsonLines(cli(binaries, fixtureHome, [...args, "vault", "list-work-items", "--all-schemas"]).stdout);
  const byId = Object.fromEntries(rows.map(({
    id, title, project_id, depth, work_item: { source, parent_id, status, readiness },
  }) => [id, { title, project_id, depth, source, parent_id, status, readiness }]));
  assert.equal(Object.keys(byId).length, rows.length, "Duplicate UUID in canonical CLI projection");
  return byId;
}

function history(binaries, fixtureHome) {
  const path = join(stateAt(fixtureHome), "workflows/revisions", `${revision}.json`);
  const snapshot = digest(readFileSync(path));
  assert.equal(snapshot, revision);
  assert.equal(cli(binaries, fixtureHome, ["workflow", "revisions"]).stdout.trim(), revision);
  const run = JSON.parse(cli(binaries, fixtureHome, ["workflow", "inspect", runId]).stdout);
  assert.deepEqual(run, golden.succeeded);
  const steps = golden.steps.map((expected, index) => {
    const traceResponse = JSON.parse(cli(binaries, fixtureHome, ["workflow", "trace", runId, String(index)]).stdout);
    assert.deepEqual(traceResponse, expected);
    return traceResponse;
  });
  const artifact = cli(binaries, fixtureHome, ["workflow", "artifact", runId, "5"]).stdout;
  assert.equal(artifact, readFileSync(join(fixture, "history/artifact.txt"), "utf8"));
  const events = jsonLines(cli(binaries, fixtureHome, ["vault", "completion-events", "--after", "0"]).stdout);
  assert.equal(events.length, 1);
  const { origin_device_id, event: { event_id, occurred_at, ...fact }, ...envelope } = events[0];
  for (const value of [origin_device_id, event_id, occurred_at]) assert.equal(typeof value, "string");
  assert.deepEqual({ ...envelope, event: fact }, golden.completion);
  const proposal = JSON.parse(cli(binaries, fixtureHome, ["proposal", "show", proposalId]).stdout);
  assert.deepEqual(proposal, golden.proposal);
  return { snapshot, run, steps, artifact, events, proposal };
}

async function capture(binaries, fixtureHome) {
  const projection = projections(binaries, fixtureHome);
  const calendar = Object.fromEntries(manifest.calendar_days.map((date) => [
    date, JSON.parse(cli(binaries, fixtureHome, [
      "--timezone", manifest.timezone, "calendar", "--date", date, "--json",
    ]).stdout),
  ]));
  const recordedHistory = await withDaemon(binaries, fixtureHome, () => history(binaries, fixtureHome));
  const root = vaultAt(fixtureHome);
  const inventory = tree(root);
  const source = documents(root, inventory);
  assert.deepEqual(Object.keys(projection).sort(), Object.keys(source.items).sort());
  return { ...source, projection, calendar, history: recordedHistory };
}

function compare(before, after, migrated) {
  assert.deepEqual(Object.keys(after.items).sort(), Object.keys(before.items).sort(), "UUID inventory");
  assert.deepEqual(after.other, before.other, "Project, calendar and other Vault files");
  assert.deepEqual(after.calendar, before.calendar, "Calendar projections");
  assert.deepEqual(after.history, before.history, "Workflow revision, run, journal and proposal");
  for (const [id, source] of Object.entries(before.items)) {
    const result = after.items[id];
    const { source: beforeSource, ...beforeView } = before.projection[id];
    const { source: afterSource, ...afterView } = after.projection[id];
    assert.deepEqual(afterView, beforeView, `Canonical CLI projection for ${id}`);
    if (migrated.has(id)) {
      assert.notEqual(source.schema, "mcbtodo.work-item/v2", `Already v2: ${id}`);
      assert.equal(result.schema, "mcbtodo.work-item/v2", id);
      assert.equal(afterSource, "native", id);
      assert.equal(result.path, `work-items/${id}.md`, id);
      assert.equal(result.markdown, source.markdown, `Markdown for ${id}`);
      const normalized = ({ project_id, ...fields }) => ({
        status: "todo", priority: "normal", tags: [], depends_on: [], time_blocks: [], evidence: [], ...fields,
      });
      const populated = (fields) => Object.fromEntries(
        Object.entries(normalized(fields)).filter(([, value]) => value !== null),
      );
      assert.deepEqual(populated(result.fields), populated(source.fields), `Front matter for ${id}`);
    } else {
      assert.deepEqual(result, source, `Unselected source ${id}`);
      assert.equal(afterSource, beforeSource, id);
    }
  }
  for (const id of migrated) assert(Object.hasOwn(before.items, id), `Unknown requested UUID ${id}`);
}

function assertReadOnly(binaries, fixtureHome, calendar) {
  const root = vaultAt(fixtureHome);
  const before = tree(root);
  const stateBefore = tree(stateAt(fixtureHome));
  const { project, legacy_task } = manifest.normal_case;
  const call = (id, name, args = {}) => [id, "tools/call", name, args];
  const replies = mcp(binaries, fixtureHome, [
    ["tools", "tools/list"],
    call("projects", "list_projects"),
    call("tasks", "list_tasks", { project_id: project }),
    call("units", "list_work_units", { project_id: project, task_id: legacy_task }),
    call("inbox", "list_inbox"),
    call("day", "calendar_day", { date: "2026-11-20" }),
    call("v2-task-filter", "list_work_units", { task_id: manifest.normal_case.native_items[0] }),
  ], { args: ["--timezone", manifest.timezone] });
  const ids = (rows) => rows.map(({ id }) => id).sort();
  assert.deepEqual(ids(replies.projects.projects), [project]);
  assert.deepEqual(ids(replies.tasks.tasks), manifest.normal_case.legacy_tasks.toSorted());
  assert.deepEqual(ids(replies.units.work_units), manifest.normal_case.memory_units.toSorted());
  const standardUnit = replies.units.work_units.find(({ id }) => id === unitId);
  assert.equal(standardUnit.project_id, project);
  assert.equal(standardUnit.task_id, legacy_task);
  assert.equal(standardUnit.revision, golden.proposal.expected_revision);
  assert.equal(standardUnit.estimated_minutes, manifest.normal_case.field_samples[unitId].estimated_minutes);
  assert.deepEqual(replies.inbox.inbox, []);
  assert.deepEqual(replies["v2-task-filter"].work_units, []);
  assert(!replies.tools.tools.some(({ name }) => ["list_work_items", "get_work_item"].includes(name)));
  assert.deepEqual(replies.day.entries.map(({ id, kind }) => [id, kind]).sort(),
    manifest.normal_case.day_entries.toSorted());
  assert.deepEqual(replies.day.entries, calendar, "CLI and MCP calendar day");
  assert.equal(replies.day.timezone, manifest.timezone);
  const after = tree(root);
  trace(`MCP Vault tree digests ${digest(JSON.stringify(before))} ${digest(JSON.stringify(after))}`);
  assert.deepEqual(after, before, "MCP reads modified the Vault");
  assert.deepEqual(tree(stateAt(fixtureHome)), stateBefore, "MCP reads modified state");
}

async function baseline(binaries) {
  // A short path keeps Unix-domain sockets within sun_path.
  const temp = mkdtempSync(join(tmpdir(), "mcb31-"));
  try {
    trace(`Source commit ${manifest.source_commit}`);
    const fixtureHome = join(temp, "home");
    await prepare(binaries, fixtureHome, true);
    const inputVault = vaultAt(fixtureHome);
    const args = ["--timezone", manifest.timezone];
    const outline = cli(binaries, fixtureHome, [...args, "outline"]).stdout;
    for (const title of manifest.normal_case.outline_titles) assert(outline.includes(title), title);
    const graph = cli(binaries, fixtureHome, [...args, "graph"]).stdout;
    for (const edge of manifest.normal_case.graph_edges) assert(graph.includes(edge), edge);
    const original = await capture(binaries, fixtureHome);
    assert.deepEqual(original.projection, readJSON(join(fixture, "projection.json")));
    for (const [id, samples] of Object.entries(manifest.normal_case.field_samples)) {
      assert(original.items[id], `Missing expected ${id}`);
      for (const [field, expected] of Object.entries(samples)) {
        assert.deepEqual(original.items[id].fields[field], expected, `${id} ${field}`);
      }
    }
    assert.equal(original.items[unitId].sha256, original.history.proposal.expected_revision);
    assertReadOnly(binaries, fixtureHome, original.calendar["2026-11-20"]);
    const bundle = join(temp, "backup");
    const restored = join(temp, "restored");
    cli(binaries, fixtureHome, ["backup", bundle]);
    cli(binaries, fixtureHome, ["restore", bundle, restored]);
    writeFileSync(join(restored, marker), manifest.source_commit);
    mkdirSync(join(restored, "runtime"), { mode: 0o700 });
    const input = tree(inputVault);
    const output = tree(vaultAt(restored));
    // Workspace backups omit the transient writer lock.
    delete input[".mcbtodo-vault.lock"];
    assert.deepEqual(output, input, "Restored Vault paths and bytes");
    trace(`Backup source and restored tree digest ${digest(JSON.stringify(input))}`);
    compare(original, await capture(binaries, restored), new Set());
    for (const [name, expectation] of Object.entries(manifest.conflicts)) {
      const root = join(temp, name);
      cpSync(join(fixture, "conflicts", name, "vault"), root, { recursive: true });
      const { stderr } = cli(binaries, fixtureHome, [...args, "--vault", root, "validate"], {
        expectedExit: expectation.validate_exit,
      });
      if (expectation.diagnostic) assert(stderr.includes(expectation.diagnostic));
    }
    trace("PASS: mixed Vault, MCP stdio, conflicts and backup/restore");
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

const [command, ...args] = process.argv.slice(2);
switch (command) {
  case "baseline":
    assert.equal(args.length, 1);
    await baseline(realpathSync(args[0]));
    break;
  case "prepare":
    assert.equal(args.length, 2);
    await prepare(realpathSync(args[0]), resolve(args[1]));
    break;
  case "tree":
    assert.equal(args.length, 1);
    console.log(JSON.stringify(tree(realpathSync(args[0])), null, 2));
    break;
  case "capture":
    assert.equal(args.length, 2);
    console.log(JSON.stringify(await capture(realpathSync(args[0]), realpathSync(args[1])), null, 2));
    break;
  case "compare":
    assert(args.length >= 2);
    compare(readJSON(args[0]), readJSON(args[1]), new Set(args.slice(2)));
    trace("PASS: UUIDs, fields, references and history preserved");
    break;
  default:
    trace("Usage: bun check.mjs baseline BIN_DIR | prepare BIN_DIR NEW_HOME | tree ROOT | capture BIN_DIR FIXTURE_HOME | compare BEFORE.json AFTER.json [MIGRATED_UUID ...]");
    process.exitCode = 2;
}
