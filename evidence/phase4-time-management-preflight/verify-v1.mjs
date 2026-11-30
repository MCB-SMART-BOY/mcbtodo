// Run with Bun. All application processes use a disposable home and Vault.
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const [cliArgument, profile = "base", daemonArgument] = process.argv.slice(2);
assert(cliArgument && daemonArgument && ["base", "runtime"].includes(profile),
  "usage: bun verify-v1.mjs /path/to/mcbtodo base|runtime /path/to/mcbtodo-daemon");
const cli = resolve(cliArgument);
const daemonBinary = resolve(daemonArgument);
const home = mkdtempSync("/tmp/mcbtodo-v1-");
const vault = join(home, ".mcbtodo", "vault");
const env = { HOME: home, PATH: process.env.PATH, TERM: "dumb", LC_ALL: "C", TZ: "UTC" };
const zone = "America/New_York";
const id = (n) => `71000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
const [project, task, first, second, native, gapSkip, gapShift, foldEarly, foldLate, midnight,
  overnight, lecture, free, legacyRule, invalid] = Array.from({ length: 15 }, (_, i) => id(i + 1));
const projectPath = "projects/lab/project.md";
const taskPath = "projects/lab/tasks/study.md";
const firstPath = "projects/lab/units/analysis.md";
const secondPath = "projects/lab/units/replicate.md";
const nativePath = "work-items/draft.md";

function put(path, schema, uuid, fields, title, version = 1) {
  const dest = join(vault, path);
  mkdirSync(dirname(dest), { recursive: true });
  writeFileSync(dest, `---\nschema: mcbtodo.${schema}/v${version}\nid: ${uuid}\n${fields.join("\n")}\n---\n\n# ${title}\n\nSynthetic note.\n`);
}

function times(start, end) {
  return `{start: "${start}", end: "${end}", timezone: ${zone}}`;
}

function timedEvent(uuid, title, start, end, extra = []) {
  put(`calendar/${uuid}.md`, "calendar-event", uuid, [
    `when: ${times(start, end).replace("{", "{kind: date_time_span, ")}`, ...extra,
  ], title);
}

function invoke(args, { input, fail, displayZone = zone, ipc = false } = {}) {
  const location = ipc ? [] : ["--vault", vault];
  const result = Bun.spawnSync([cli, "--timezone", displayZone, ...location, ...args], {
    cwd: home, env, stdin: input === undefined ? "ignore" : Buffer.from(input),
    stdout: "pipe", stderr: "pipe", timeout: 10_000,
  });
  const out = result.stdout.toString();
  const err = result.stderr.toString();
  if (fail) {
    assert.notEqual(result.exitCode, 0, args.join(" "));
    assert.match(err, fail, `${args.join(" ")}\n${err}`);
  } else {
    assert.equal(result.exitCode, 0, `${args.join(" ")}\n${err}`);
  }
  return out;
}

const day = (date, opts) => JSON.parse(invoke(
  ["calendar", "--date", date, "--json", ...(opts?.ipc ? ["--daemon"] : [])], opts,
));
const doc = (path) => readFileSync(join(vault, path), "utf8");
const lineJson = (output) => output.trim().split("\n").filter(Boolean).map((line) => JSON.parse(line));
const item = (uuid) => lineJson(invoke(["vault", "list-work-items", "--id", uuid]))[0];
const blockCount = (uuid, date) => day(date).filter((row) => row.id === uuid && row.kind === "time_block").length;

function tool(name, calls) {
  const responses = lineJson(invoke(["mcp", "serve"], {
    input: calls.map((arguments_, i) => JSON.stringify({
      jsonrpc: "2.0", id: i, method: "tools/call", params: {
        name, arguments: arguments_, _meta: {
          "io.modelcontextprotocol/protocolVersion": "2026-07-28",
          "io.modelcontextprotocol/clientCapabilities": {},
        },
      },
    })).join("\n") + "\n",
  }));
  assert.equal(responses.length, calls.length);
  return responses.map(({ result, error }) => {
    assert(result && !result.isError, JSON.stringify({ result, error }));
    return result.structuredContent;
  });
}

function approval(uuid, replay = false) {
  // util-linux script supplies both a controlling PTY and the confirmation bytes.
  const command = 'exec "$PHASE4_CLI" --vault "$PHASE4_VAULT" --timezone "$PHASE4_ZONE" proposal apply "$PHASE4_PROPOSAL"';
  return Bun.spawn(["script", "-qefc", command, "/dev/null"], {
    cwd: home,
    env: { ...env, PHASE4_CLI: cli, PHASE4_VAULT: vault, PHASE4_ZONE: zone, PHASE4_PROPOSAL: uuid },
    stdin: Buffer.from(replay ? "" : "apply\n"), stdout: "pipe", stderr: "pipe",
  });
}

async function applied(child) {
  const [code, out, err] = await Promise.all([
    child.exited, new Response(child.stdout).text(), new Response(child.stderr).text(),
  ]);
  assert.equal(code, 0, out + err);
  assert.match(out, /Applied proposal/);
}

let daemon;
try {
  invoke(["init"], { ipc: true });
  writeFileSync(join(home, ".config", "mcbtodo", "config.toml"), `timezone = "${zone}"\n`);
  put(projectPath, "project", project, [
    "active_period: {kind: date_span, start: 2026-10-01, through: 2026-12-31}",
    "deadline: {kind: date, value: 2026-11-10}",
  ], "Research project");
  put(taskPath, "task", task, [`project_id: ${project}`, "tags: [legacy]"], "Experiment");
  put(firstPath, "work-unit", first, [
    `project_id: ${project}`, `parent_task_id: ${task}`, "estimated_minutes: 0",
    'deadline: {kind: date_time, value: "2026-11-10T23:30:00-05:00", timezone: America/New_York}',
    "time_blocks:",
    `  - when: ${times("2026-11-10T09:00:00-05:00", "2026-11-10T09:30:00-05:00")}`,
    "    availability: free # keep this comment",
  ], "Legacy analysis");
  put(secondPath, "work-unit", second, [
    `project_id: ${project}`, `parent_task_id: ${task}`, `depends_on: [${first}]`, "estimated_minutes: 60",
  ], "Legacy replication");
  if (profile === "base") {
    put(nativePath, "work-item", native, [
      `project_id: ${project}`, `depends_on: [${first}]`, "estimated_minutes: 120",
      `planned_time: ${times("2026-11-10T13:00:00-05:00", "2026-11-10T14:00:00-05:00")}`,
    ], "Native draft", 2);
  }

  function recurring(uuid, title, start, through, clock, endClock, offset, gap, fold) {
    timedEvent(uuid, title, `${start}T${clock}${offset}`, `${start}T${endClock}${offset}`, [
      `recurrence: {start: ${start}, through: ${through}, frequency: daily, dst: {gap: ${gap}, fold: ${fold}}}`,
    ]);
  }
  recurring(gapSkip, "Gap skips", "2026-03-07", "2026-03-09", "02:30:00", "03:30:00", "-05:00", "skip", "earlier");
  recurring(gapShift, "Gap shifts", "2026-03-07", "2026-03-09", "02:30:00", "03:30:00", "-05:00", "next_valid", "earlier");
  recurring(foldEarly, "Fold earlier", "2026-10-31", "2026-11-01", "01:30:00", "02:30:00", "-04:00", "skip", "earlier");
  recurring(foldLate, "Fold later", "2026-10-31", "2026-11-01", "01:30:00", "02:30:00", "-04:00", "skip", "later");
  timedEvent(midnight, "Ends at midnight", "2026-11-09T23:00:00-05:00", "2026-11-10T00:00:00-05:00");
  timedEvent(overnight, "Spans midnight", "2026-11-09T23:30:00-05:00", "2026-11-10T00:30:00-05:00");
  timedEvent(lecture, "Busy lab meeting", "2026-11-10T10:00:00-05:00", "2026-11-10T11:00:00-05:00");
  timedEvent(free, "Free office hour", "2026-11-10T11:00:00-05:00", "2026-11-10T12:00:00-05:00", ["availability: free"]);
  put(`calendar/${legacyRule}.md`, "calendar-event", legacyRule, [
    "when: {kind: date_span, start: 2026-11-03, through: 2026-11-03}",
    "recurrence: {start: 2026-11-03, through: 2026-11-17, frequency: weekly, dst: {gap: skip, fold: earlier}}",
    "availability: free",
  ], "Recurring legacy all-day note");
  invoke(["validate"]);

  const gap = day("2026-03-08");
  assert(!gap.some((row) => row.id === gapSkip));
  const shifted = gap.find((row) => row.id === gapShift).occurrence;
  assert.equal(shifted.start, "2026-03-08T03:00:00-04:00");
  assert.equal(shifted.end, "2026-03-08T04:00:00-04:00");
  const fold = day("2026-11-01");
  assert.equal(fold.find((row) => row.id === foldEarly).occurrence.start, "2026-11-01T01:30:00-04:00");
  assert.equal(fold.find((row) => row.id === foldEarly).occurrence.end, "2026-11-01T01:30:00-05:00");
  assert.equal(fold.find((row) => row.id === foldLate).occurrence.start, "2026-11-01T01:30:00-05:00");
  assert.equal(fold.find((row) => row.id === foldLate).occurrence.end, "2026-11-01T02:30:00-05:00");
  const invalidPath = `calendar/${invalid}.md`;
  timedEvent(invalid, "Invalid literal", "2026-03-08T02:30:00-05:00", "2026-03-08T04:00:00-04:00");
  invoke(["validate"], { fail: /offset/iu });
  timedEvent(invalid, "Unsupported exception", "2026-03-07T02:30:00-05:00", "2026-03-07T03:30:00-05:00", [
    "recurrence: {start: 2026-03-07, frequency: daily, exceptions: [2026-03-08]}",
  ]);
  invoke(["validate"], { fail: /unknown field `exceptions`/iu });
  rmSync(join(vault, invalidPath));
  const nextDay = day("2026-11-10");
  assert.equal(day("2026-11-09").filter((row) => [midnight, overnight].includes(row.id)).length, 2);
  assert(!nextDay.some((row) => row.id === midnight));
  assert(nextDay.some((row) => row.id === overnight));
  assert(!nextDay.some((row) => row.id === legacyRule && row.busy));
  for (const date of ["2026-11-03", "2026-11-10", "2026-11-17"]) {
    assert.equal(day(date).filter((row) => row.id === legacyRule).length, 1);
  }
  assert(!day("2026-11-18").some((row) => row.id === legacyRule));
  assert(nextDay.some((row) => row.id === project && row.kind === "active_period" && !row.busy));
  assert(nextDay.some((row) => row.id === project && row.kind === "deadline" && !row.busy));
  const utc = day("2026-11-11", { displayZone: "UTC" });
  assert(utc.some((row) => row.id === first && row.kind === "deadline" && !row.busy));
  assert(!utc.some((row) => row.id === project && row.kind === "deadline"));
  assert(nextDay.some((row) => row.id === lecture && row.busy));
  assert(nextDay.some((row) => row.id === free && !row.busy));
  console.log("PASS v1 offsets, DST skip/next_valid and folds, midnight, recurrence bound and exception rejection, activity/deadline/occupancy");

  daemon = Bun.spawn([daemonBinary], { cwd: home, env, stdin: "ignore", stdout: "ignore", stderr: "inherit" });
  const socket = join(home, ".mcbtodo", "state", "mcbtodo-daemon.sock");
  for (let i = 0; !existsSync(socket) && i < 150; i++) {
    assert.equal(daemon.exitCode, null, "daemon exited before listening");
    await Bun.sleep(20);
  }
  assert(existsSync(socket), "isolated daemon socket missing");
  if (profile === "base") {
    const legacyBytes = [projectPath, taskPath, firstPath, secondPath].map(doc);
    assert.equal(item(first).work_item.estimated_minutes, 0);
    assert.equal(item(native).work_item.estimated_minutes, 120);
    assert.equal(blockCount(native, "2026-11-10"), 1);
    const revision = item(native).revision;
    invoke(["vault", "set-work-item-estimate", "--id", native, "--revision", revision, "--minutes", "90"]);
    assert.equal(item(native).work_item.estimated_minutes, 90);
    invoke(["vault", "clear-work-item-estimate", "--id", native, "--revision", revision], { fail: /revision/iu });
    invoke(["vault", "clear-work-item-estimate", "--id", native, "--revision", item(native).revision]);
    assert.equal(item(native).work_item.estimated_minutes ?? null, null);
    invoke(["vault", "set-work-item-plan", "--id", native, "--revision", item(native).revision,
      "--start", "2026-11-10T10:15:00-05:00", "--end", "2026-11-10T10:45:00-05:00"]);
    assert(day("2026-11-10").some((row) => row.id === native && row.busy &&
      row.occurrence.start === "2026-11-10T10:15:00-05:00"));
    invoke(["vault", "clear-work-item-plan", "--id", native, "--revision", item(native).revision]);
    assert.equal(blockCount(native, "2026-11-10"), 0);
    assert.deepEqual([projectPath, taskPath, firstPath, secondPath].map(doc), legacyBytes);
    console.log("PASS native planning revision, deliberate overlap accepted, clear/set and legacy byte preservation");
  }

  const readUnits = () => tool("list_work_units", [{ task_id: task }])[0].work_units;
  const beforeFirst = doc(firstPath);
  const beforeSecond = doc(secondPath);
  const revisions = new Map(readUnits().map((row) => [row.id, row.revision]));
  const write = (uuid, request_id, start, end) => ({
    work_unit_id: uuid, expected_revision: revisions.get(uuid), request_id, start, end, availability: "busy",
  });
  const one = write(first, id(30), "2026-11-10T09:30:00-05:00", "2026-11-10T10:30:00-05:00");
  const two = write(second, id(31), "2026-11-10T10:00:00-05:00", "2026-11-10T10:45:00-05:00");
  const submitted = tool("propose_create_time_block", [one, one, two]);
  assert.deepEqual(submitted.map((result) => result.proposal_id), [id(30), id(30), id(31)]);
  assert.deepEqual(submitted.map((result) => result.status), ["queued", "queued", "queued"]);
  assert.equal(doc(firstPath), beforeFirst);
  assert.equal(doc(secondPath), beforeSecond);
  await Promise.all([applied(approval(id(30))), applied(approval(id(31)))]);
  await applied(approval(id(30), true));
  assert.equal(blockCount(first, "2026-11-10"), 2);
  assert.equal(blockCount(second, "2026-11-10"), 1);
  assert(doc(firstPath).includes("availability: free # keep this comment"));
  assert(doc(secondPath).includes(`depends_on: [${first}]`));
  assert(doc(firstPath).endsWith("# Legacy analysis\n\nSynthetic note.\n"));
  console.log("PASS MCP queue, two concurrent CLI approvals of overlapping blocks both committed, receipt replay and legacy bytes");

  const focusTarget = profile === "base" ? native : task;
  const timer = (args, fail) => invoke(["timer", "--json", ...args], { ipc: true, fail });
  timer(["start", "--unit", focusTarget], /no work unit/iu);
  const active = JSON.parse(timer(["start", "--unit", first])).session;
  assert.equal(active.work_unit_id, first);
  assert.equal(JSON.parse(timer(["status"])).state, "running");
  assert.equal(JSON.parse(timer(["stop"])).session.id, active.id);
  const direct = day("2026-11-10").map(JSON.stringify).sort();
  assert.deepEqual(day("2026-11-10", { ipc: true }).map(JSON.stringify).sort(), direct);
  console.log("PASS isolated daemon Calendar parity and Focus accepts legacy WorkUnit only");
  console.log(`PASS ${profile}`);
} finally {
  if (daemon) {
    daemon.kill();
    await daemon.exited;
  }
  rmSync(home, { recursive: true, force: true });
}
