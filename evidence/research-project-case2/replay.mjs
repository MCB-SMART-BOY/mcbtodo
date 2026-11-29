#!/usr/bin/env bun
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import {
  appendFileSync, closeSync, mkdirSync, mkdtempSync, openSync, readFileSync,
  readdirSync, rmSync, writeFileSync,
} from "node:fs";
import { join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const [binArg, outputArg] = process.argv.slice(2);
assert(binArg && outputArg && process.argv.length === 4,
  "usage: bun evidence/research-project-case2/replay.mjs BIN_DIR NEW_OUTPUT_DIR");
const bin = resolve(binArg);
const output = resolve(outputArg);
const inputPath = fileURLToPath(new URL(
  "../../tests/fixtures/research-project-case2/input.json", import.meta.url,
));
const expected = JSON.parse(readFileSync(new URL(
  "../../tests/fixtures/research-project-case2/expected.json", import.meta.url,
)));
const [cliBin, daemonBin] = ["mcbtodo", "mcbtodo-daemon"].map((name) => join(bin, name));
const pretty = (value) => `${JSON.stringify(value, null, 2)}\n`;
const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");
const quote = (word) => `'${word.replaceAll("'", "'\\''")}'`;
const command = (argv) => argv.map(quote).join(" ");
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const sha256 = /^[0-9a-f]{64}$/;

// Refuse to mix two captures or replace existing files.
mkdirSync(output);

function inventory(root, path = root) {
  return readdirSync(path, { withFileTypes: true })
    .sort((a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : 0)
    .flatMap((entry) => {
      const full = join(path, entry.name);
      if (entry.isDirectory()) return inventory(root, full);
      assert(entry.isFile(), `unexpected file type: ${full}`);
      return [[relative(root, full), digest(readFileSync(full))]];
    });
}

function buildInputs(path) {
  mkdirSync(path);
  const seed = readFileSync(inputPath);
  const input = JSON.parse(seed);
  const { experiment, schedule } = input;
  const csv = [
    "sample,reference,signal",
    ...experiment.samples.map(({ sample, reference, signal }) => `${sample},${reference},${signal}`),
  ].join("\n") + "\n";
  const measurements = experiment.samples.map(({ sample, reference, signal }) => ({
    sample, ratio: signal / reference, passed: signal / reference === experiment.expected_ratio,
  }));
  const passed = measurements.filter((row) => row.passed).length;
  assert.equal(passed, experiment.artifact.passed_samples);
  const report = [
    `# ${experiment.artifact.title}`, "",
    `Experiment ${experiment.id} · ${experiment.measurement}`,
    `Expected ratio ${experiment.expected_ratio} · passed ${passed}/${measurements.length}`,
    "", `Input CSV SHA-256: ${digest(csv)}`, "",
    "| Sample | Ratio | Result |", "| --- | ---: | --- |",
    ...measurements.map(({ sample, ratio, passed }) => `| ${sample} | ${ratio} | ${passed ? "pass" : "fail"} |`),
  ].join("\n") + "\n";
  const graph = [
    "schema: mcbtodo.workflow/v1", "id: case2-signal-ratio", "name: Case 2 signal ratios",
    `entry: ${experiment.artifact.node}`, "nodes:",
    `  ${experiment.artifact.node}: {kind: action, action: report.create}`,
    "literals:", `  - to: {node: ${experiment.artifact.node}, port: summary}`,
    `    value: ${JSON.stringify(report)}`, "",
  ].join("\n");
  const busy = schedule.busy;
  const ics = [
    "BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//mcbtodo//Case 2 synthetic//EN",
    "BEGIN:VEVENT", `UID:${busy.uid}`, "DTSTAMP:20261001T000000Z",
    `DTSTART:${busy.start_utc}`, `DTEND:${busy.end_utc}`, `SUMMARY:${busy.title}`,
    "END:VEVENT", "END:VCALENDAR", "",
  ].join("\r\n");
  for (const [name, bytes] of Object.entries({
    "input.json": seed, "measurements.csv": csv, "experiment-report.md": report,
    "graph.yaml": graph, "busy.ics": ics,
  })) writeFileSync(join(path, name), bytes);
  return { input, report, files: inventory(path) };
}

const scratch = mkdtempSync("/tmp/mcbtodo-case2-");
async function replay(label) {
  const root = join(scratch, label);
  const home = join(root, "home");
  const vault = join(home, ".mcbtodo", "vault");
  mkdirSync(home, { recursive: true, mode: 0o700 });
  const inputDir = join(root, "inputs");
  const { input, report, files } = buildInputs(inputDir);
  const { schedule, projects, native, legacy, experiment } = input;
  const runOutput = join(output, label);
  mkdirSync(runOutput);
  const logPath = join(runOutput, "commands.log");
  const trace = (text) => appendFileSync(logPath, `${text}\n`);
  const env = {
    HOME: home, TMPDIR: "/tmp", PATH: "/usr/bin:/bin", LANG: "C.UTF-8",
    TZ: "UTC", TERM: "dumb", NO_COLOR: "1",
  };
  const ids = {};
  const vaultChecks = {};
  let daemon;
  let daemonCount = 0;

  trace(`cwd=${home}\n${JSON.stringify(env)}\nVault=${vault}`);
  function call(args, { code = 0, diagnostic, retry = false, input } = {}) {
    const argv = [cliBin, "--timezone", schedule.timezone, ...args];
    const result = Bun.spawnSync(argv, {
      cwd: home, env, stdin: input === undefined ? "ignore" : Buffer.from(input),
      stdout: "pipe", stderr: "pipe", timeout: 10_000,
    });
    const stdout = result.stdout.toString();
    const stderr = result.stderr.toString();
    trace(`$ ${command(argv)}\n${input ? `[stdin]\n${input}` : ""}[stdout]\n${stdout}[stderr]\n${stderr}[exit ${result.exitCode}]`);
    if (retry && result.exitCode === 1 && /[Nn]o such file or directory|[Cc]onnection refused/.test(stderr)) {
      return null;
    }
    assert.equal(result.exitCode, code, command(argv) + "\n" + stderr);
    if (diagnostic) assert.match(stderr, diagnostic);
    return stdout;
  }
  const json = (args) => JSON.parse(call(args));
  const v = (...args) => call(["vault", ...args]);
  const item = (name) => {
    const row = json(["vault", "list-work-items", "--id", ids[name]]);
    assert.equal(row.id, ids[name]);
    assert.equal(row.revision, digest(readFileSync(row.source_path)));
    return row;
  };
  function remember(name, output) {
    const [id] = output.trim().split(" ");
    assert.match(id, uuid);
    assert(!Object.values(ids).includes(id), `duplicate identity for ${name}: ${id}`);
    ids[name] = id;
    return id;
  }
  function normalize(id) {
    if (id === null) return null;
    const entry = Object.entries(ids).find(([, value]) => value === id);
    assert(entry, `unknown UUID ${id}`);
    return entry[0];
  }
  function edit(name, op, ...args) {
    const before = item(name);
    const receipt = v(op, "--id", before.id, "--revision", before.revision, ...args).trim();
    const after = item(name);
    assert.equal(receipt, `${after.id} ${after.revision}`);
    assert.notEqual(after.revision, before.revision);
    return after;
  }
  const day = (ipc = true) => json([
    "calendar", "--date", schedule.date, "--json", ...(ipc ? ["--daemon"] : []),
  ]);
  const inspect = () => json(["workflow", "inspect", ids.run]);
  const evidence = (name) => {
    const row = json(["vault", "work-item-evidence", "--id", ids[name]]);
    assert.equal(row.id, ids[name]);
    assert.equal(row.revision, item(name).revision);
    return row;
  };
  function preservesVault(name, args, code, diagnostic) {
    const before = inventory(vault);
    call(args, { code, diagnostic });
    const after = inventory(vault);
    const proof = { exit: code, before: digest(pretty(before)), after: digest(pretty(after)) };
    vaultChecks[name] = proof;
    trace(`[${name}] ${JSON.stringify(proof)}`);
    assert.deepEqual(after, before, name);
  }
  async function wait(label, get) {
    const deadline = Date.now() + 8000;
    while (Date.now() < deadline) {
      const value = get();
      if (value) return value;
      await Bun.sleep(30);
    }
    throw Error(`Timed out waiting for ${label}`);
  }
  async function startDaemon() {
    const argv = [daemonBin, "--worker-slots", "1"];
    const fd = openSync(join(runOutput, `daemon-${++daemonCount}.log`), "wx");
    try {
      daemon = Bun.spawn(argv, { cwd: home, env, stdin: "ignore", stdout: fd, stderr: fd });
    } finally {
      closeSync(fd);
    }
    trace(`$ ${command(argv)} [pid ${daemon.pid}]`);
    await wait("private Focus socket", () => {
      assert.equal(daemon.exitCode, null, "daemon exited during readiness check");
      return call(["timer", "status", "--json"], { retry: true });
    });
  }
  async function stopDaemon() {
    if (!daemon) return;
    trace(`$ kill -TERM ${daemon.pid}`);
    daemon.kill("SIGTERM");
    const exit = await daemon.exited;
    trace(`[daemon exit ${exit}, signal ${daemon.signalCode}]`);
    daemon = undefined;
  }
  function projectRows() {
    const outline = call(["outline", "--daemon"]).trimEnd().split("\n");
    const projectTitles = outline.filter((title) => !title.startsWith(" "));
    assert.deepEqual(projectTitles.sort(), Object.values(projects).map(({ title }) => title).sort());
    const query = {
      jsonrpc: "2.0", id: 1, method: "tools/call", params: {
        name: "list_projects", arguments: {}, _meta: {
          "io.modelcontextprotocol/protocolVersion": "2026-07-28",
          "io.modelcontextprotocol/clientCapabilities": {},
        },
      },
    };
    const response = JSON.parse(call(["mcp", "serve"], { input: `${JSON.stringify(query)}\n` }));
    assert.equal(response.id, query.id);
    assert(!response.error && !response.result.isError, JSON.stringify(response));
    const rows = response.result.structuredContent.projects;
    assert.equal(rows.length, Object.keys(projects).length);
    return Object.fromEntries(Object.entries(projects).map(([name, spec]) => {
      const row = rows.find((candidate) => candidate.id === ids[name]);
      assert(row);
      assert.equal(row.title, spec.title);
      assert.equal(row.revision, digest(readFileSync(join(vault, "projects", spec.slug, "project.md"))));
      return [name, { id: normalize(row.id), title: row.title, depth: 0 }];
    }));
  }
  function nativeRows() {
    const raw = call(["vault", "list-work-items"]).trim().split("\n").map((line) => JSON.parse(line));
    assert.deepEqual(raw.map((row) => row.id).sort(), Object.keys(native).map((name) => ids[name]).sort());
    return Object.fromEntries(Object.entries(native).map(([name, spec]) => {
      const row = item(name);
      const fields = row.work_item;
      assert.equal(row.title, spec.title);
      assert.equal(row.project_id, ids[spec.project]);
      assert.equal(fields.parent_id, spec.parent && ids[spec.parent]);
      assert.equal(row.depth, spec.depth);
      assert.equal(fields.source, "native");
      return [name, {
        id: name, title: row.title, project_id: normalize(row.project_id),
        parent_id: normalize(fields.parent_id), depth: row.depth, source: fields.source,
        status: fields.status, blocked: row.blocked,
        readiness: {
          kind: fields.readiness.kind,
          prerequisite_ids: (fields.readiness.prerequisite_ids ?? []).map(normalize),
        },
        depends_on: (fields.depends_on ?? []).map(normalize),
        estimated_minutes: fields.estimated_minutes ?? null, planned_time: fields.planned_time ?? null,
      }];
    }));
  }
  function assertReadiness(row, kind, names = []) {
    assert.equal(row.blocked, kind === "blocked");
    assert.equal(row.work_item.readiness.kind, kind);
    assert.deepEqual(row.work_item.readiness.prerequisite_ids ?? [], names.map((name) => ids[name]));
  }
  function assertEvidence(name, storedRevision, references) {
    const row = evidence(name);
    const source = name === "legacyUnit" ? "legacy_work_unit" : "native";
    assert.equal(row.source, source);
    assert.equal(row.workflow_revision, storedRevision);
    assert.deepEqual(row.evidence, references);
    return {
      id: normalize(row.id), source: row.source, workflow_revision: row.workflow_revision,
      references: row.evidence.map(({ run_id, step_index }) => ({ run_id: normalize(run_id), step_index })),
    };
  }
  function assertArtifact(revision) {
    const run = inspect();
    assert.equal(run.id, ids.run);
    assert.equal(run.revision, revision);
    assert.equal(run.state, "succeeded");
    assert.equal(run.step_count, 1);
    const step = json(["workflow", "trace", ids.run, "0"]);
    assert.equal(step.trace.node, experiment.artifact.node);
    assert.equal(step.trace.status, "succeeded");
    const bytes = call(["workflow", "artifact", ids.run, "0"]);
    assert.equal(bytes, report);
    assert.deepEqual(step.artifact, {
      media_type: experiment.artifact.media_type, sha256: digest(bytes), size_bytes: Buffer.byteLength(bytes),
    });
    return {
      id: normalize(run.id), revision: run.revision, state: run.state, step_count: run.step_count,
      node_id: step.trace.node, step_index: 0,
      artifact_bytes: Buffer.byteLength(bytes), artifact_sha256: digest(bytes),
    };
  }

  try {
    call(["init"]);
    // Daemon planning validates against its workspace zone, not the CLI display override.
    const config = join(home, ".config", "mcbtodo", "config.toml");
    writeFileSync(config, `timezone = ${JSON.stringify(schedule.timezone)}\n`);
    trace(`[test configuration] ${config}\n${readFileSync(config, "utf8")}`);
    for (const [name, spec] of Object.entries(projects)) {
      remember(name, v("create-project", "--slug", spec.slug, "--title", spec.title,
        "--active-from", schedule.active_from, "--active-through", schedule.active_through,
        "--deadline", schedule.active_through));
    }
    await startDaemon();
    for (const [name, spec] of Object.entries(native)) {
      const placement = spec.parent ? ["--parent", ids[spec.parent]] : ["--project", ids[spec.project]];
      remember(name, v("create-work-item", "--title", spec.title, ...placement));
      if (spec.estimate) edit(name, "set-work-item-estimate", "--minutes", String(spec.estimate));
    }
    const createdProjects = projectRows();
    nativeRows();
    assertReadiness(item("analysis"), "ready");
    const oldAnalysis = item("analysis");
    const blocked = edit("analysis", "add-work-item-dependency", "--prerequisite", ids.calibrate);
    assertReadiness(blocked, "blocked", ["calibrate"]);
    const replicateBlocked = edit("replicate", "add-work-item-dependency", "--prerequisite", ids.analysis);
    assertReadiness(replicateBlocked, "blocked", ["analysis"]);
    preservesVault("cycle", ["vault", "add-work-item-dependency", "--id", ids.calibrate,
      "--revision", item("calibrate").revision, "--prerequisite", ids.analysis], 1, /cycle/i);
    preservesVault("stale-dependency", ["vault", "remove-work-item-dependency", "--id", ids.analysis,
      "--revision", oldAnalysis.revision, "--prerequisite", ids.calibrate], 1, /revision changed/i);
    const calibration = edit("calibrate", "set-work-item-status", "--status", "completed");
    assert.equal(calibration.work_item.status, "completed");
    const ready = item("analysis");
    assertReadiness(ready, "ready");
    assert.deepEqual(ready.work_item.depends_on, [ids.calibrate]);
    assertReadiness(item("replicate"), "blocked", ["analysis"]);

    call(["calendar", "import-ical", join(inputDir, "busy.ics")]);
    const meetings = day().filter((row) => row.title === schedule.busy.title);
    assert.equal(meetings.length, 1);
    assert.equal(meetings[0].kind, "event");
    assert.equal(meetings[0].busy, true);
    remember("meeting", meetings[0].id);
    const planned = edit("analysis", "set-work-item-plan", "--start", schedule.baseline_plan.start,
      "--end", schedule.baseline_plan.end);
    const span = {
      start: schedule.baseline_plan.start, end: schedule.baseline_plan.end, timezone: schedule.timezone,
    };
    assert.deepEqual(planned.work_item.planned_time, span);
    preservesVault("stale-plan", ["vault", "set-work-item-plan", "--id", ids.analysis,
      "--revision", ready.revision, "--start", schedule.rejected_plan.start,
      "--end", schedule.rejected_plan.end], 1, /revision changed/i);
    preservesVault("native-legacy-block", ["vault", "create-time-block", "--unit", ids.analysis,
      "--start", schedule.rejected_plan.start, "--end", schedule.rejected_plan.end], 1, /work unit/i);
    const plannedRows = day().filter((row) => row.id === ids.analysis && row.kind === "time_block");
    assert.equal(plannedRows.length, 1);
    assert.equal(plannedRows[0].busy, true);
    for (const endpoint of ["start", "end"]) {
      assert.equal(Date.parse(plannedRows[0].occurrence[endpoint]), Date.parse(span[endpoint]));
    }

    preservesVault("native-focus", ["timer", "start", "--unit", ids.analysis, "--json"], 1, /no work unit/i);
    assert.equal(json(["timer", "status", "--json"]).session, null);
    remember("legacyTask", v("capture", "--project", ids.study, "--title", legacy.task));
    remember("legacyUnit", v("create-work-unit", "--project", ids.study, "--task", ids.legacyTask,
      "--title", legacy.unit, "--estimated-minutes", "0"));
    const legacyBefore = item("legacyUnit");
    v("create-time-block", "--unit", ids.legacyUnit, "--availability", "free",
      "--start", schedule.legacy_free.start, "--end", schedule.legacy_free.end);
    assert.notEqual(item("legacyUnit").revision, legacyBefore.revision);
    const free = day().filter((row) => row.id === ids.legacyUnit && row.kind === "time_block");
    assert.equal(free.length, 1);
    assert.equal(free[0].busy, false);

    const started = json(["timer", "start", "--unit", ids.legacyUnit, "--json"]);
    remember("focusSession", started.session.id);
    assert.equal(started.state, "running");
    assert.equal(started.session.work_unit_id, ids.legacyUnit);
    await Bun.sleep(1150);
    const stopped = json(["timer", "stop", "--json"]);
    assert.equal(stopped.state, "idle");
    assert.equal(stopped.session.id, ids.focusSession);
    assert.equal(stopped.session.work_unit_id, ids.legacyUnit);
    assert.equal(stopped.session.started_at, started.session.started_at);
    assert(stopped.session.stopped_at && stopped.session.elapsed_seconds >= 1);
    const focusDate = new Intl.DateTimeFormat("en-CA", {
      timeZone: schedule.timezone, dateStyle: "short",
    }).format(new Date(started.session.started_at));
    const focusReport = () => json(["timer", "report", "--date", focusDate, "--json"]);
    const daily = focusReport();
    assert.equal(daily.session_count, 1);
    assert.equal(daily.needs_review_count, 0);
    assert.equal(daily.total_elapsed_seconds, stopped.session.elapsed_seconds);
    assert.equal(daily.by_work_unit.length, 1);
    assert.equal(daily.by_work_unit[0].project_id, ids.study);
    assert.equal(daily.by_work_unit[0].work_unit_id, ids.legacyUnit);

    const revision = call(["workflow", "publish", join(inputDir, "graph.yaml")]).trim();
    assert.match(revision, sha256);
    const queued = json(["workflow", "run", revision]);
    assert.equal(queued.revision, revision);
    remember("run", queued.id);
    await wait("Workflow report", () => {
      const run = inspect();
      assert(!["failed", "cancelled", "outcome_unknown"].includes(run.state));
      return run.state === "succeeded";
    });
    const workflow = assertArtifact(revision);
    assertEvidence("analysis", null, []);
    preservesVault("native-evidence", ["vault", "complete", "--unit", ids.analysis,
      "--evidence", `${ids.run}:0`], 1, /no work unit/i);
    v("bind-workflow", "--unit", ids.legacyUnit, "--revision", revision);
    preservesVault("legacy-invalid-step", ["vault", "complete", "--unit", ids.legacyUnit,
      "--evidence", `${ids.run}:99`], 1, /step.*(99|not found)|not found/i);
    v("complete", "--unit", ids.legacyUnit, "--evidence", `${ids.run}:0`);
    assert.equal(item("legacyUnit").work_item.status, "completed");
    const references = [{ run_id: ids.run, step_index: 0 }];
    const legacyEvidence = assertEvidence("legacyUnit", revision, references);
    preservesVault("legacy-repeat-evidence", ["vault", "complete", "--unit", ids.legacyUnit,
      "--evidence", `${ids.run}:0`], 0);
    assert.deepEqual(assertEvidence("legacyUnit", revision, references), legacyEvidence);

    call(["validate"]);
    const workItems = nativeRows();
    const calendar = day();
    assert.deepEqual(day(false), calendar);
    const beforeRestart = inventory(vault);
    await stopDaemon();
    await startDaemon();
    assert.deepEqual(nativeRows(), workItems);
    const project = projectRows();
    assert.deepEqual(project, createdProjects);
    assert.deepEqual(day(), calendar);
    assert.deepEqual(json(["timer", "status", "--json"]), stopped);
    assert.deepEqual(focusReport(), daily);
    assert.deepEqual(assertArtifact(revision), workflow);
    assert.deepEqual(assertEvidence("legacyUnit", revision, references), legacyEvidence);
    const nativeEvidence = assertEvidence("analysis", null, []);
    assert.deepEqual(inventory(vault), beforeRestart);
    const stable = {
      project, work_item: workItems, calendar: calendar
        .filter((row) => row.kind === "time_block" || row.id === ids.meeting)
        .map((row) => ({ ...row, id: normalize(row.id) })),
      focus: {
        id: normalize(stopped.session.id), work_unit_id: normalize(stopped.session.work_unit_id),
        state: stopped.state, session_count: daily.session_count, needs_review_count: daily.needs_review_count,
      },
      workflow, evidence: { native: nativeEvidence, legacy: legacyEvidence },
    };
    for (const [group, rows] of Object.entries({
      project: Object.values(stable.project), work_item: Object.values(stable.work_item),
      calendar: stable.calendar, focus: [stable.focus], workflow: [stable.workflow],
    })) {
      for (const row of rows) {
        assert.deepEqual(Object.keys(row).sort(), [...input.stable_fields[group]].sort());
      }
    }
    for (const row of Object.values(stable.evidence)) {
      const { references, ...target } = row;
      assert.deepEqual(
        [...Object.keys(target), "run_id", "step_index"].sort(), [...input.stable_fields.evidence].sort(),
      );
    }
    const summary = {
      inputs_sha256: digest(pretty(files)), inputs: files, stable_sha256: digest(pretty(stable)),
      stable_fields: input.stable_fields, vault_sha256: digest(pretty(beforeRestart)),
      vault_inventory: beforeRestart, ids, vault_checks: vaultChecks, stable,
    };
    writeFileSync(join(runOutput, "summary.json"), pretty(summary));
    writeFileSync(join(runOutput, "experiment-report.md"), report);
    return summary;
  } finally {
    await stopDaemon();
  }
}

try {
  const a = await replay("rebuild-a");
  const b = await replay("rebuild-b");
  assert.deepEqual(a.inputs, b.inputs);
  assert.deepEqual(a.stable, b.stable);
  const allocated = Object.keys(a.ids).filter((name) => name !== "meeting");
  for (const name of allocated) assert.notEqual(a.ids[name], b.ids[name], name);
  assert.equal(a.ids.meeting, b.ids.meeting, "the import derives its UUID from its fixture UID");
  const rebuilds = [a, b].map(({ inputs_sha256, stable_sha256, vault_sha256, stable }) => ({
    inputs_sha256, stable_sha256, vault_sha256, artifact_sha256: stable.workflow.artifact_sha256,
  }));
  for (const { vault_sha256, ...frozen } of rebuilds) assert.deepEqual(frozen, expected);
  const comparison = {
    fixture: "section18-research-project-case2-v1",
    rebuilds,
    dynamically_allocated: allocated,
    deterministic_import: "meeting",
    binaries: Object.fromEntries([cliBin, daemonBin].map((path) => [path, digest(readFileSync(path))])),
  };
  writeFileSync(join(output, "comparison.json"), pretty(comparison));
  process.stdout.write(pretty(comparison));
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
