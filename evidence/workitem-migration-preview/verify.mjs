import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { Database } from "bun:sqlite";
import {
  cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  readlinkSync, rmSync, unlinkSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

assert.equal(process.argv.length, 5, "Usage: bun verify.mjs ITEM31_FIXTURE BASELINE_BIN CANDIDATE_BIN");
const [fixture, baseline, candidate] = process.argv.slice(2).map((path) => resolve(path));
const manifest = JSON.parse(readFileSync(join(fixture, "manifest.json"), "utf8"));
const normal = manifest.normal_case;
const binding = normal.workflow;
const temporary = mkdtempSync(join(tmpdir(), "mcbpreview-"));
const home = join(temporary, "home");
const vaultAt = (root) => join(root, ".mcbtodo/vault");
const stateAt = (root) => join(root, ".mcbtodo/state");
const hash = (data) => createHash("sha256").update(data).digest("hex");
const bytes = (path) => readFileSync(path, "utf8");
const lines = (text) => text.trim().split("\n").filter(Boolean).map(JSON.parse);
const args = ["--timezone", manifest.timezone];
const preview = [...args, "vault", "work-item", "reviewed-migration-preview", "--json"];
const sha = (file) => hash(readFileSync(file));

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
    stdin: input === undefined ? "ignore" : Buffer.from(input), timeout: 25_000,
  });
  const stdout = result.stdout.toString();
  const stderr = result.stderr.toString();
  if (!quiet || result.exitCode !== status) {
    console.error(`$ ${JSON.stringify(argv)} [exit ${result.exitCode}]`);
    if (input) console.error(input.trimEnd());
    if (stdout) console.error(stdout.trimEnd());
    if (stderr) console.error(stderr.trimEnd());
  }
  assert.equal(result.exitCode, status);
  return { stdout, stderr };
}

function cli(arguments_, options = {}) {
  return run([join(options.binaries ?? candidate, "mcbtodo"), ...arguments_], options);
}

function fixtureCommand(command, binaries, root) {
  return run([process.execPath, join(fixture, "check.mjs"), command, binaries, root], {
    root: temporary, binaries,
  }).stdout;
}

function tree(root, directory = "") {
  const result = {};
  for (const name of readdirSync(join(root, directory)).sort()) {
    const relative = join(directory, name);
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

function stable(root, action) {
  const before = tree(root);
  const result = action();
  const after = tree(root);
  assert.deepEqual(after, before, root);
  console.error(`Tree ${root} SHA-256 before=${hash(JSON.stringify(before))} after=${hash(JSON.stringify(after))}`);
  return result;
}

const issue = (row, code) => row.issues.find((entry) => entry.code === code);
const link = (row, relation, id) => row.references.find((entry) => entry.relation === relation && entry.id === id);
const rowsById = ({ items }) => Object.fromEntries(items.map((row) => [row.id, row]));

function checkMixed(report, query, history) {
  assert.equal(report.schema, "mcbtodo.work-item-migration-preview/v1");
  const expectedIds = [...normal.legacy_tasks, ...normal.memory_units, ...normal.planning_apply_slice.slice(1)].sort();
  assert.deepEqual(report.items.map(({ id }) => id), expectedIds);
  const byId = rowsById(report);
  for (const { id, source, proposed, references } of report.items) {
    const original = bytes(join(vaultAt(home), source.path));
    const [, yaml, markdown] = original.match(/^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)([\s\S]*)$/);
    const legacy = Bun.YAML.parse(yaml);
    const current = query.find((row) => row.id === id);
    assert(current, id);
    assert.deepEqual(source, { schema: legacy.schema, path: source.path, revision: hash(original) });
    assert.equal(legacy.id, id);
    assert.equal(proposed.schema, "mcbtodo.work-item/v2");
    assert.equal(proposed.path, `work-items/${id}.md`);
    assert.equal(proposed.markdown, markdown);
    assert.equal(proposed.title, current.title);
    const { fields } = proposed;
    assert.equal(fields.id, id);
    assert.equal(fields.status, legacy.status ?? "todo");
    assert.equal(fields.project_id, legacy.project_id);
    assert.equal(fields.project_id, current.project_id);
    assert.equal(fields.parent_id, legacy.parent_task_id);
    assert.equal(fields.priority, legacy.priority ?? "normal");
    assert.deepEqual(fields.tags, legacy.tags ?? []);
    for (const field of ["estimated_minutes", "deadline", "active_period", "workflow_revision", "evidence", "depends_on"]) {
      const original = legacy[field];
      const expected = Array.isArray(original) && original.length === 0 ? undefined : original ?? undefined;
      assert.deepEqual(fields[field], expected, `${id} ${field}`);
    }
    assert.deepEqual(fields.time_blocks, legacy.time_blocks?.length ? legacy.time_blocks.map((block) => ({
      availability: "busy", ...block,
    })) : undefined);
    assert.equal(fields.planned_time, undefined);
    assert.equal(references[0].id, normal.project);
    assert.equal(references[0].relation, "project");
    if (legacy.parent_task_id) {
      assert(link({ references }, "parent", legacy.parent_task_id));
      assert(link(byId[legacy.parent_task_id], "child", id));
    }
    for (const dependency of legacy.depends_on ?? []) {
      assert(link({ references }, "prerequisite", dependency));
      assert(link(byId[dependency], "dependent", id));
      assert(byId[dependency].issues.some((entry) => (
        entry.code === "legacy_reference_requires_review" && entry.relation === "dependent" && entry.id === id
      )));
    }
  }
  assert(link(byId[normal.legacy_task], "child", normal.hierarchy.legacy_task_child));
  const template = byId[normal.recurring_task_template];
  assert.deepEqual(issue(template, "unsupported_recurrence").value, normal.field_samples[template.id].recurrence);
  for (const id of normal.recurring_task_occurrences) {
    const occurrence = byId[id];
    assert.deepEqual(issue(occurrence, "unsupported_occurrence").value, normal.field_samples[id].occurrence);
    assert(link(template, "recurrence_occurrence", id));
    assert(link(occurrence, "recurrence_template", template.id));
  }
  assert(issue(byId[normal.planning_apply_slice[0]], "legacy_reference_requires_review"));
  assert.equal(byId[normal.planning_apply_slice[1]].disposition, "previewable");
  assert.equal(byId[normal.core_apply_slice[0]].disposition, "previewable");
  const mapped = byId[binding.bound_unit];
  assert.equal(mapped.proposed.fields.workflow_revision, binding.revision);
  assert.deepEqual(mapped.proposed.fields.evidence, [{ run_id: binding.run_id, step_index: binding.evidence_step }]);
  assert(issue(mapped, "legacy_workflow_binding"));
  assert.deepEqual(mapped.issues
    .filter(({ code }) => code === "evidence_requires_workspace_review")
    .map(({ reference }) => reference), mapped.proposed.fields.evidence);
  assert.equal(mapped.source.revision, history.proposal.expected_revision);
  assert.equal(history.proposal.operation.target_id, binding.bound_unit);
  const [fact] = report.completion_journal;
  const { pending, resulting_revision, trigger_workflows, ...event } = fact;
  assert.deepEqual([pending, resulting_revision, trigger_workflows], [false, mapped.source.revision, true]);
  assert.deepEqual([event], history.events);
  assert.equal(issue(mapped, "completion_history").event_id, event.event.event_id);
  console.error("PASS mixed source bytes, fields, references, mapping dispositions and completion identity");
}

function readViews(binaries, mixed) {
  const options = { binaries };
  const rows = lines(cli([...args, "vault", "list-work-items", "--all-schemas"], options).stdout);
  const day = JSON.parse(cli([...args, "calendar", "--date", "2026-11-20", "--json"], options).stdout);
  const outline = cli([...args, "outline"], options).stdout;
  const graph = cli([...args, "graph"], options).stdout;
  const calls = [
    ["list_projects", {}],
    ["list_tasks", { project_id: normal.project }],
    ["list_work_units", { task_id: normal.legacy_task }],
    ["list_inbox", {}],
    ["calendar_day", { date: "2026-11-20" }],
  ];
  if (mixed) calls.push(["list_work_items", {}], ["get_work_item", { id: binding.bound_unit }]);
  const requests = calls.map(([name, arguments_], id) => JSON.stringify({
    jsonrpc: "2.0", id, method: "tools/call", params: {
      name, arguments: arguments_,
      _meta: {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
      },
    },
  }));
  const replies = lines(cli([...args, "mcp", "serve"], { ...options, input: requests.join("\n") + "\n" }).stdout)
    .map(({ result }) => result.structuredContent);
  assert.deepEqual(replies[4].entries, day);
  if (mixed) {
    assert.deepEqual(replies[5].work_items, rows);
    assert.deepEqual(replies[6].work_item, rows.find(({ id }) => id === binding.bound_unit));
  }
  return { rows, day, outline, graph, legacyMcp: replies.slice(0, 5) };
}

function restore(root, suffix) {
  const bundle = join(temporary, `backup-${suffix}`);
  const restored = join(temporary, `restored-${suffix}`);
  cli(["backup", bundle], { root });
  cli(["restore", bundle, restored], { root });
  const before = tree(vaultAt(root));
  delete before[".mcbtodo-vault.lock"];
  assert.deepEqual(tree(vaultAt(restored)), before);
  console.error(`Source and restored Vault SHA-256 ${hash(JSON.stringify(before))}`);
  mkdirSync(join(restored, "runtime"), { mode: 0o700 });
  writeFileSync(join(restored, ".workitem-phase1-fixture"), manifest.source_commit);
  return restored;
}

function checkConflicts() {
  const source = (name) => join(fixture, "conflicts", name, "vault");
  for (const [name, expectation] of Object.entries(manifest.conflicts)) {
    const root = join(temporary, name);
    cpSync(source(name), root, { recursive: true });
    stable(root, () => {
      const command = [...preview, "--vault", root];
      const runOptions = { status: expectation.validate_exit };
      const first = cli(command, runOptions);
      assert.deepEqual(cli(command, runOptions), first);
      if (expectation.validate_exit) {
        assert.equal(first.stdout, "");
        assert(first.stderr.includes(expectation.diagnostic));
        return;
      }
      const row = rowsById(JSON.parse(first.stdout))[expectation.id];
      assert.equal(row.disposition, "blocked");
      if (expectation.occupied_path) {
        assert.deepEqual(issue(row, "target_path_occupied"), {
          code: "target_path_occupied", path: expectation.occupied_path, occupant_id: expectation.occupant_id,
        });
      } else {
        assert(issue(row, "unsupported_recurrence"));
      }
    });
  }
  const base = manifest.conflicts["target-path-collision"];
  for (const name of ["unknown-field", "legacy-only-reminder", "previewable-root"]) {
    const root = join(temporary, name);
    cpSync(source("target-path-collision"), root, { recursive: true });
    unlinkSync(join(root, base.occupied_path));
    const task = join(root, "projects/collision/tasks/legacy.md");
    if (name === "unknown-field") {
      writeFileSync(task, bytes(task).replace("\nschema:", "\nlegacy_relation: {ambiguous: true}\nschema:"));
    }
    const reminderId = "54000000-0000-4000-8000-000000000001";
    if (name === "legacy-only-reminder") {
      mkdirSync(join(root, "reminders"));
      writeFileSync(join(root, "reminders/link.md"), [
        "---", "schema: mcbtodo.reminder/v1", `id: ${reminderId}`, `target_id: ${base.id}`,
        "schedule:", "  kind: once",
        "  at: {value: '2026-11-25T10:00:00+08:00', timezone: Asia/Shanghai}", "---", "# Legacy reminder", "",
      ].join("\n"));
    }
    stable(root, () => {
      const { stdout } = cli([...preview, "--vault", root]);
      const row = rowsById(JSON.parse(stdout))[base.id];
      if (name === "unknown-field") assert.equal(issue(row, "unknown_field").pointer, "/legacy_relation");
      if (name === "legacy-only-reminder") {
        assert(link(row, "reminder", reminderId));
        assert.equal(issue(row, "legacy_reference_requires_review").id, reminderId);
      }
      assert.equal(row.disposition, name === "previewable-root" ? "previewable" : "blocked");
    });
  }
  for (const mode of ["pending", "corrupt"]) {
    const root = join(temporary, `journal-${mode}`);
    cpSync(vaultAt(home), root, { recursive: true });
    const path = join(root, ".mcbtodo-events.sqlite3");
    if (mode === "pending") {
      using database = new Database(path);
      assert.equal(database.run("UPDATE work_unit_completions SET pending = 1 WHERE sequence = 1").changes, 1);
    } else {
      writeFileSync(path, "damaged fixture");
    }
    stable(root, () => {
      const { stdout, stderr } = cli([...preview, "--vault", root], { status: mode === "corrupt" ? 1 : 0 });
      if (mode === "corrupt") {
        assert.equal(stdout, "");
        assert(stderr.includes("reading completion journal for migration preview"));
      } else {
        const report = JSON.parse(stdout);
        assert.equal(report.completion_journal[0].pending, true);
        assert(report.items.every((row) => issue(row, "pending_completion_in_vault")));
      }
    });
  }
}

const schedule = "54000000-0000-4000-8000-000000000002";
async function withDaemon(root, action) {
  const socket = join(stateAt(root), "mcbtodo-daemon.sock");
  assert(!existsSync(socket));
  const daemon = Bun.spawn([join(candidate, "mcbtodo-daemon")], {
    cwd: root, env: env(root, candidate), stdout: "pipe", stderr: "pipe",
  });
  const logs = Promise.all([new Response(daemon.stdout).text(), new Response(daemon.stderr).text()]);
  try {
    for (let attempt = 0; !existsSync(socket); attempt++) {
      assert(attempt < 120 && daemon.exitCode === null, "isolated daemon did not start");
      await Bun.sleep(50);
    }
    await action();
  } finally {
    daemon.kill();
    console.error(`Isolated daemon [exit ${await daemon.exited}, signal ${daemon.signalCode}]`, ...(await logs));
    if (existsSync(socket) && lstatSync(socket).isSocket()) unlinkSync(socket);
  }
}

function triggerProgress(root) {
  const source = join(stateAt(root), "workflow.sqlite3");
  const copy = mkdtempSync(join(temporary, "progress-"));
  for (const suffix of ["", "-wal", "-shm"]) {
    if (existsSync(source + suffix)) cpSync(source + suffix, join(copy, `workflow.sqlite3${suffix}`));
  }
  using db = new Database(join(copy, "workflow.sqlite3"), { readonly: true });
  const rules = db.query("SELECT * FROM workflow_completion_rules WHERE schedule_id = ?").all(schedule);
  const receipts = db.query("SELECT * FROM workflow_completion_receipts WHERE schedule_id = ?").all(schedule);
  console.error(`Trigger progress ${JSON.stringify({ rules, receipts })}`);
  return { rules, receipts };
}

async function checkTrigger() {
  const target = normal.core_apply_slice[0];
  await withDaemon(home, async () => {
    cli(["workflow", "schedule", "work-unit-completed", binding.revision, target, "--id", schedule]);
    cli(["vault", "complete", "--unit", target]);
    for (let attempt = 0; attempt < 120; attempt++) {
      const run = cli(["workflow", "runs"], { quiet: true }).stdout;
      if (run.includes(schedule)) {
        cli(["workflow", "runs"]);
        return;
      }
      await Bun.sleep(50);
    }
    assert.fail("completion trigger did not deliver");
  });
  const progress = triggerProgress(home);
  assert.equal(progress.rules[0].cursor, 2);
  assert.equal(progress.rules[0].work_unit_id, target);
  assert.equal(progress.receipts.length, 1);
  const report = stable(home, () => cli(preview).stdout);
  const events = JSON.parse(report).completion_journal;
  assert.equal(progress.receipts[0].event_id, events[1].event.event_id);
  assert.deepEqual(triggerProgress(home), progress);
  const restored = restore(home, "trigger");
  assert.deepEqual(triggerProgress(restored), progress);
  assert.equal(stable(restored, () => cli(preview, { root: restored }).stdout), report);
  await withDaemon(restored, async () => {
    const runId = progress.receipts[0].run_id;
    const run = JSON.parse(cli(["workflow", "inspect", runId], { root: restored }).stdout);
    assert.equal(run.id, runId);
    assert.equal(run.schedule_id, schedule);
  });
  assert.deepEqual(triggerProgress(restored), progress);
  console.error("PASS trigger cursor, receipt and run binding preserved across preview, restore and daemon reopen");
}

try {
  fixtureCommand("prepare", baseline, home);
  const before = JSON.parse(fixtureCommand("capture", baseline, home));
  stable(home, () => {
    const original = cli(preview).stdout;
    assert.equal(cli(preview).stdout, original);
    const candidateViews = readViews(candidate, true);
    assert.deepEqual(candidateViews, readViews(baseline, true));
    checkMixed(JSON.parse(original), candidateViews.rows, before.history);
  });
  assert.deepEqual(JSON.parse(fixtureCommand("capture", candidate, home)), before);
  const restored = restore(home, "history");
  assert.deepEqual(JSON.parse(fixtureCommand("capture", candidate, restored)), before);
  assert.equal(stable(home, () => cli(preview).stdout), stable(restored, () => cli(preview, { root: restored }).stdout));
  checkConflicts();
  await checkTrigger();
  console.error("PASS all read-only migration preview scenarios");
} finally {
  rmSync(temporary, { recursive: true, force: true });
}
