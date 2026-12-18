// Run with Bun. Each CLI invocation opens the disposable Vault in a new process.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { Database } from "bun:sqlite";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const [cliArg, daemonArg] = process.argv.slice(2);
assert(cliArg && daemonArg, "usage: bun replay.mjs <mcbtodo> <mcbtodo-daemon>");
const cli = resolve(cliArg);
const daemon = resolve(daemonArg);
const scratch = mkdtempSync("/tmp/mcbtodo-schedule-");
const zone = "America/New_York";
const env = { HOME: scratch, PATH: process.env.PATH, TERM: "dumb", LC_ALL: "C", TZ: "UTC" };
const id = n => `71000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
const nov = "2026-11-10";
const spring = "2026-03-08";
const at = (date, time, offset = "-05:00") => `${date}T${time}:00${offset}`;
const span = (start, end) => ({ start, end, timezone: zone });
const timed = (start, end, date = nov, offset) => span(at(date, start, offset), at(date, end, offset));
const hours = (...ranges) => ranges.map(([start, end]) => ({ start, end }));
const pathFor = (dir, uuid) => `${dir}/${uuid}.md`;
const doc = (schema, uuid, fields, title) => `---\nschema: mcbtodo.${schema}\nid: ${uuid}\n${fields.join("\n")}\n---\n\n# ${title}\n\nSynthetic note.\n`;
let vault;
let invocation = 0;
let child;

function run(args, fail, useDefault = false) {
  const argv = ["--timezone", zone, ...(useDefault ? [] : ["--vault", vault]), ...args];
  const result = Bun.spawnSync([cli, ...argv], { cwd: scratch, env, stdout: "pipe", stderr: "pipe", timeout: 10_000 });
  const error = result.stderr.toString();
  const command = argv.map(arg => arg.replaceAll(scratch, "$SCRATCH"));
  console.log(JSON.stringify({ cli: command, exit: result.exitCode, ...(error ? { stderr: error.replaceAll(scratch, "$SCRATCH") } : {}) }));
  if (fail) {
    assert.notEqual(result.exitCode, 0, JSON.stringify(command));
    assert.match(error, fail);
  } else {
    assert.equal(result.exitCode, 0, JSON.stringify(command) + "\n" + error);
  }
  return result.stdout.toString();
}
const parse = (args, useDefault = false) => JSON.parse(run(args, undefined, useDefault));
const schedule = (...args) => parse(["availability", ...args]);
const day = date => parse(["calendar", "--date", date, "--json"]);
const dateReport = date => schedule("windows", "--from", date, "--through", date);
const exactReport = (start, end, date = nov, offset) => schedule("windows", "--start", at(date, start, offset), "--end", at(date, end, offset));
const clocks = spans => spans.map(({ start, end }) => [start.slice(11, 16), end.slice(11, 16)]);
const item = uuid => parse(["vault", "list-work-items", "--id", uuid]);
const blocks = (uuid, date) => schedule("blocks", ...(uuid ? ["--target", uuid] : []), ...(date ? ["--from", date, "--through", date] : []));
const receipt = (draft, fail) => {
  const args = ["availability", "preview", "--file", jsonFile(draft)];
  return fail ? run(args, fail) : jsonFile(parse(args));
};
const confirm = (file, fail) => fail ? run(["availability", "confirm", "--file", file, "--yes"], fail) : schedule("confirm", "--file", file, "--yes");
const windowed = (weekly, overrides) => ({ timezone: zone, weekly, overrides });
const setHours = (data, revision, fail) => {
  const args = ["availability", "set", "--id", id(100), "--file", jsonFile(data), ...(revision ? ["--revision", revision] : [])];
  return fail ? run(args, fail) : parse(args);
};
const draft = (changes, ...targets) => ({ changes, targets: Object.fromEntries(targets.map(uuid => [uuid, item(uuid).revision])) });
const change = (uuid, target, blockSpan, options = {}) => ({ title: `Block ${uuid.slice(-4)}`, block: { id: uuid, target, span: blockSpan, ...options } });
const edit = (stored, fields) => ({ expected_revision: stored.revision, block: { ...stored.block, ...fields } });

function jsonFile(value) {
  const path = join(scratch, `request-${++invocation}.json`);
  writeFileSync(path, JSON.stringify(value));
  return path;
}
function scenario(name, inDefaultVault = false) {
  vault = inDefaultVault ? join(scratch, ".mcbtodo", "vault") : join(scratch, name);
  if (!inDefaultVault) mkdirSync(vault, { recursive: true });
  console.log(`SCENARIO ${name}`);
}
function put(path, contents) {
  const absolute = join(vault, path);
  mkdirSync(dirname(absolute), { recursive: true });
  writeFileSync(absolute, contents);
}
function snapshot(path = vault, prefix = "") {
  return readdirSync(path, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name)).flatMap(entry => {
    if (entry.name === ".mcbtodo-vault.lock") return [];
    const absolute = join(path, entry.name);
    const relative = prefix + entry.name;
    return entry.isDirectory()
      ? [[relative + "/"], ...snapshot(absolute, relative + "/")]
      : [[relative, createHash("sha256").update(readFileSync(absolute)).digest("hex")]];
  });
}
function native(uuid, fields = []) {
  put(pathFor("work-items", uuid), doc("work-item/v2", uuid, fields, "Native work"));
}
function event(uuid, eventSpan, availability = "busy", extras = []) {
  put(pathFor("calendar", uuid), doc("calendar-event/v1", uuid,
    [`when: ${JSON.stringify({ kind: "date_time_span", ...eventSpan })}`, `availability: ${availability}`, ...extras], "Historical event"));
}
const weekly = { tuesday: hours(["09:00", "12:00"], ["13:00", "17:00"]) };
const target = id(5);
const first = id(101);
const second = id(102);

try {
  scenario("42-independent-identity");
  native(target, ["estimated_minutes: 120"]);
  const initialTarget = item(target).revision;
  assert.equal(schedule("show"), null);
  const written = setHours(windowed(weekly));
  assert.equal(schedule("show").revision, written.revision);
  const unchanged = snapshot();
  setHours(windowed(weekly), "bad-revision", /stale revision/i);
  const initialDraft = draft([change(first, target, timed("09:00", "10:00")), change(second, target, timed("11:00", "12:00"))], target);
  const preview = receipt(initialDraft);
  run(["availability", "confirm", "--file", preview], /--yes/);
  assert.deepEqual(snapshot(), unchanged);
  assert.deepEqual(confirm(preview).map(row => row.id), [first, second]);
  assert.deepEqual(day(nov).filter(row => row.kind === "time_block").map(row => row.id).sort(), [first, second]);
  const [originalFirst, originalSecond] = blocks(target, nov);
  assert.deepEqual([originalFirst.block.id, originalSecond.block.id], [first, second]);
  assert.equal(originalFirst.block.target, target);
  assert.equal(originalSecond.block.target, target);
  const oldMove = receipt(draft([edit(originalSecond, { span: timed("15:00", "16:00") })], target));
  confirm(receipt(draft([edit(originalSecond, { span: timed("13:00", "14:00") })], target)));
  const [stillFirst, moved] = blocks(target);
  assert.deepEqual(stillFirst.block, originalFirst.block);
  assert.equal(stillFirst.revision, originalFirst.revision);
  assert.deepEqual(moved.block, { ...originalSecond.block, span: timed("13:00", "14:00") });
  const beforeStale = snapshot();
  confirm(oldMove, /stale revision/i);
  assert.deepEqual(snapshot(), beforeStale);
  confirm(receipt(draft([edit(moved, { status: "cancelled" })], target)));
  assert.deepEqual(day(nov).filter(row => row.kind === "time_block").map(row => row.id), [first]);
  assert.deepEqual(blocks(target, nov)[1].occurrences, []);
  assert.equal(item(target).revision, initialTarget);
  console.log("PASS fixed WorkItem UUID and revision, two stable blocks across processes, move, stale, cancel and explicit approval");

  scenario("42-availability-and-legacy-focus", true);
  run(["init"], undefined, true);
  writeFileSync(join(scratch, ".config", "mcbtodo", "config.toml"), `timezone = "${zone}"\n`);
  const project = id(1), task = id(2), unit = id(3);
  const projectPath = "projects/lab/project.md";
  put(projectPath, doc("project/v1", project,
    ["active_period: {kind: date_span, start: 2026-10-01, through: 2026-12-31}", `deadline: {kind: date, value: ${nov}}`], "Lab"));
  const occurrenceTask = "f9ecb4cd-b6d7-5f33-b4fa-c7a9d22d066a";
  put("projects/lab/tasks/template.md", doc("task/v1", "02051d37-d7d9-4331-88f5-ce38a1a36f05", [
    `project_id: ${project}`, "recurrence: {start: 2026-11-21, through: 2026-11-28, frequency: weekly, dst: {gap: skip, fold: earlier}}",
  ], "Legacy template"));
  put("projects/lab/tasks/materialized.md", doc("task/v1", occurrenceTask, [
    `project_id: ${project}`, "occurrence: {template_id: 02051d37-d7d9-4331-88f5-ce38a1a36f05, date: 2026-11-21}",
  ], "Legacy scheduled date"));
  put("projects/lab/tasks/study.md", doc("task/v1", task, [`project_id: ${project}`], "Study"));
  put("projects/lab/units/analysis.md", doc("work-unit/v1", unit, [`project_id: ${project}`, `parent_task_id: ${task}`, "estimated_minutes: 0",
    "time_blocks:", `  - when: ${JSON.stringify(timed("13:00", "13:30"))}`, "    availability: busy",
    `  - when: ${JSON.stringify(timed("13:30", "14:00"))}`, "    availability: free # preserved",
  ], "Legacy analysis"));
  native(target, [`project_id: ${project}`, `depends_on: [${unit}]`, `planned_time: ${JSON.stringify(timed("13:00", "13:30"))}`]);
  event(id(12), timed("10:00", "11:00"));
  event(id(13), timed("10:30", "11:30"), "free");
  put(pathFor("calendar", id(14)), doc("calendar-event/v1", id(14), [
    "when: {kind: date_span, start: 2026-11-03, through: 2026-11-03}",
    "recurrence: {start: 2026-11-03, through: 2026-11-17, frequency: weekly, dst: {gap: skip, fold: earlier}}", "availability: free",
  ], "Recurring legacy event"));
  setHours(windowed(weekly));
  const legacy = snapshot();
  confirm(receipt(draft([change(first, target, timed("14:00", "15:00"))], target)));
  const writtenBlocks = snapshot();
  assert.deepEqual(writtenBlocks.filter(([path]) => !path.startsWith("time-blocks/")), legacy);
  const report = exactReport("09:00", "17:00");
  assert.deepEqual(clocks(report.availability.working_windows), [["09:00", "12:00"], ["13:00", "17:00"]]);
  assert.deepEqual(clocks(report.availability.available_slots), [["09:00", "10:00"], ["11:00", "12:00"], ["13:30", "14:00"], ["15:00", "17:00"]]);
  assert.equal(report.total_available_minutes, 270);
  assert.deepEqual(report.availability.busy_intervals.map(row => row.sources.map(source => source.kind)), [
    ["calendar_event"], ["legacy_embedded_time_block", "work_item_planned_time"], ["standalone_time_block"],
  ]);
  assert(report.non_busy_markers.some(row => row.owner_id === project && row.kind === "active_period"));
  assert(report.non_busy_markers.some(row => row.owner_id === project && row.kind === "deadline"));
  assert(report.non_busy_markers.some(row => row.owner_id === occurrenceTask && row.kind === "scheduled_date"));
  assert.deepEqual(clocks(exactReport("10:30", "13:45").availability.available_slots), [["11:00", "12:00"], ["13:30", "13:45"]]);
  const calendar = day(nov);
  assert(calendar.some(row => row.id === id(13) && !row.busy));
  assert(calendar.some(row => row.id === id(14) && !row.busy));
  assert.equal(calendar.filter(row => row.id === unit && row.kind === "time_block").length, 2);
  assert.equal(calendar.filter(row => row.id === target && row.kind === "time_block").length, 1);
  assert.deepEqual(snapshot(), writtenBlocks);
  console.log("PASS #42 availability totals, clipping, provenance, legacy Calendar and non-busy markers");

  async function startDaemon() {
    child = Bun.spawn([daemon], { cwd: scratch, env, stdin: "ignore", stdout: "ignore", stderr: "inherit" });
    const socket = join(scratch, ".mcbtodo", "state", "mcbtodo-daemon.sock");
    for (let i = 0; i < 200; i++) {
      assert.equal(child.exitCode, null, "isolated daemon exited");
      if (existsSync(socket)) {
        const ping = Bun.spawnSync([cli, "--timezone", zone, "timer", "--json", "status"], { cwd: scratch, env, stdout: "ignore", stderr: "ignore" });
        if (ping.exitCode === 0) return;
      }
      await Bun.sleep(20);
    }
    assert.fail("isolated daemon did not respond");
  }
  async function stopDaemon() {
    child.kill();
    await child.exited;
    child = undefined;
  }
  await startDaemon();
  const timer = (...args) => parse(["timer", "--json", ...args], true);
  const focus = timer("start", "--unit", unit).session;
  assert.equal(focus.work_unit_id, unit);
  assert.equal(timer("start", "--unit", unit).session.id, focus.id);
  assert.equal(timer("stop").session.id, focus.id);
  await stopDaemon();
  // Seed a fixed historical start and elapsed value in the existing schema.
  const db = new Database(join(scratch, ".mcbtodo", "state", "focus.sqlite3"), { readwrite: true });
  db.run("UPDATE focus_sessions SET started_at = ?, stopped_at = ?, elapsed_ns = ? WHERE id = ?",
    ["2026-11-10T04:50:00Z", "2026-11-10T05:10:00Z", 1_200_000_000_000, focus.id]);
  db.close();
  await startDaemon();
  const reopened = timer("status").session;
  assert.equal(reopened.id, focus.id);
  assert.equal(reopened.work_unit_id, unit);
  const previousDay = timer("report", "--date", "2026-11-09");
  assert.equal(previousDay.total_elapsed_seconds, 1200);
  assert.equal(previousDay.by_work_unit[0].work_unit_id, unit);
  assert.equal(timer("report", "--date", nov).total_elapsed_seconds, 0);
  assert.deepEqual(parse(["calendar", "--date", nov, "--json", "--daemon"], true), calendar);
  assert.deepEqual(exactReport("09:00", "17:00"), report);
  assert.deepEqual(snapshot(), writtenBlocks);
  await stopDaemon();
  console.log("PASS isolated daemon legacy Focus session UUID and target, fixed start-day attribution, Calendar parity and no Busy from elapsed time");

  scenario("42-series-exceptions");
  setHours(windowed({ tuesday: hours(["09:00", "13:00"]) }));
  const series = id(110);
  const seriesChange = change(series, undefined, timed("10:00", "11:00", "2026-11-03"), {
    recurrence: { start: "2026-11-03", through: "2026-11-17", frequency: "weekly", dst: { gap: "skip", fold: "earlier" } },
    exceptions: [
      { original_date: nov, action: { kind: "skip" } },
      { original_date: "2026-11-17", action: { kind: "replace", span: timed("12:00", "13:00", "2026-11-17") } },
    ],
  });
  confirm(receipt(draft([seriesChange])));
  for (const [date, free, count] of [
    ["2026-11-03", [["09:00", "10:00"], ["11:00", "13:00"]], 1],
    [nov, [["09:00", "13:00"]], 0],
    ["2026-11-17", [["09:00", "12:00"]], 1],
    ["2026-11-24", [["09:00", "13:00"]], 0],
  ]) {
    assert.deepEqual(clocks(dateReport(date).availability.available_slots), free);
    assert.equal(day(date).filter(row => row.id === series).length, count);
  }
  const occurrence = blocks(undefined, "2026-11-17")[0];
  assert(occurrence.occurrences[0].is_replacement);
  assert.deepEqual(day("2026-11-17")[0].occurrence_key, { series_id: series, original_date: "2026-11-17" });
  const beforeSameException = snapshot();
  confirm(receipt(draft([edit(occurrence, {})])));
  assert.deepEqual(snapshot(), beforeSameException);
  console.log("PASS bounded weekly series, skip, replacement, original occurrence key and repeat of identical exceptions");

  scenario("42-dst-and-midnight");
  setHours(windowed({}, Object.fromEntries(["2026-03-07", spring, "2026-10-31", "2026-11-01", "2026-11-09", nov]
    .map((date, i) => [date, i === 5 ? hours(["00:00", "01:00"]) : hours(["00:00", "24:00"])]))));
  const invalidGap = change(id(111), undefined, span(at(spring, "02:30"), at(spring, "04:00", "-04:00")));
  const beforeGap = snapshot();
  receipt(draft([invalidGap]), /offset/i);
  assert.deepEqual(snapshot(), beforeGap);
  const recurring = (uuid, start, through, startClock, endClock, offset, gap, fold) =>
    change(uuid, undefined, timed(startClock, endClock, start, offset), { recurrence: { start, through, frequency: "daily", dst: { gap, fold } } });
  confirm(receipt(draft([recurring(id(112), "2026-03-07", spring, "02:30", "03:30", "-05:00", "skip", "earlier")])));
  assert.equal(dateReport(spring).availability.busy_intervals.length, 0);
  const skip = blocks().find(row => row.block.id === id(112));
  confirm(receipt(draft([edit(skip, { status: "cancelled" }), recurring(id(113), "2026-03-07", spring, "02:30", "03:30", "-05:00", "next_valid", "earlier")])));
  assert.deepEqual(dateReport(spring).availability.busy_intervals[0].span, timed("03:00", "04:00", spring, "-04:00"));
  const foldDate = "2026-11-01";
  // The two fold series use distinct anchors at the two actual offsets, and
  // the fold policy picks their respective occurrences on November 1.
  const foldEarlier = recurring(id(114), foldDate, foldDate, "01:30", "02:30", "-04:00", "skip", "earlier");
  foldEarlier.block.span.end = at(foldDate, "01:30", "-05:00");
  const foldLater = recurring(id(115), foldDate, foldDate, "01:30", "02:30", "-05:00", "skip", "later");
  confirm(receipt(draft([foldEarlier, foldLater])));
  const folds = day(foldDate);
  assert.deepEqual(folds.map(row => [row.occurrence.start, row.occurrence.end]), [
    [at(foldDate, "01:30", "-04:00"), at(foldDate, "01:30", "-05:00")],
    [at(foldDate, "01:30", "-05:00"), at(foldDate, "02:30", "-05:00")],
  ]);
  assert.deepEqual(folds.map(row => row.occurrence_key.fold), ["earlier", "later"]);
  const midnight = id(116), overnight = id(117);
  confirm(receipt(draft([
    change(midnight, undefined, span(at("2026-11-09", "22:30"), at(nov, "00:00")), { availability: "free" }),
    change(overnight, undefined, span(at("2026-11-09", "23:30"), at(nov, "00:30"))),
  ])));
  assert(day("2026-11-09").some(row => row.id === midnight));
  assert(day("2026-11-09").some(row => row.id === overnight));
  assert(!day(nov).some(row => row.id === midnight));
  assert(day(nov).some(row => row.id === overnight));
  assert.deepEqual(clocks(dateReport(nov).availability.available_slots), [["00:30", "01:00"]]);
  console.log("PASS New York gap rejection/skip/next_valid, disambiguated folds, midnight carry and half-open end");

  scenario("65-case2-approval");
  const analysis = id(201), draftTarget = id(203), replicate = id(202);
  native(analysis, ["estimated_minutes: 180", `deadline: ${JSON.stringify({ kind: "date_time", value: at(nov, "14:00"), timezone: zone })}`]);
  native(draftTarget, ["estimated_minutes: 60"]);
  native(replicate, ["estimated_minutes: 60", `depends_on: [${analysis}]`]);
  setHours(windowed(weekly));
  const a = change(id(211), analysis, timed("09:00", "10:00"));
  const b1 = change(id(212), draftTarget, timed("09:30", "10:30"));
  const b2 = change(id(213), draftTarget, timed("11:00", "12:00"));
  const aReview = receipt(draft([a], analysis));
  const bDraft = draft([b1, b2], draftTarget);
  const bReview = receipt(bDraft);
  confirm(aReview);
  const beforeConflict = snapshot();
  confirm(bReview, /conflict.*standalone_time_block/i);
  assert.deepEqual(snapshot(), beforeConflict);
  assert.deepEqual(blocks(draftTarget), []);
  const touch = change(id(214), draftTarget, timed("10:00", "11:00"));
  const overlap = change(id(215), draftTarget, timed("10:30", "11:30"));
  receipt(draft([touch, overlap], draftTarget), /batch_conflicts.*first_candidate_id/i);
  assert.deepEqual(snapshot(), beforeConflict);
  confirm(receipt(draft([touch, b2], draftTarget)));
  assert.deepEqual(blocks(draftTarget).map(row => row.block.id), [b2.block.id, touch.block.id]);
  console.log("PASS two clients preview before the winning confirmation, losing batch has zero writes, sibling conflict and adjacency");

  scenario("65-external-busy-and-stale");
  native(draftTarget);
  const workSchedule = setHours(windowed(weekly));
  const externalDraft = draft([b1, b2], draftTarget);
  const externalReview = receipt(externalDraft);
  const eventPath = join(scratch, "external.ics");
  writeFileSync(eventPath, ["BEGIN:VCALENDAR", "VERSION:2.0", "BEGIN:VEVENT", `UID:${id(220)}`, "SUMMARY:Concurrent busy",
    "DTSTART:20261110T144500Z", "DTEND:20261110T150000Z", "END:VEVENT", "END:VCALENDAR", ""].join("\r\n"));
  run(["calendar", "import-ical", eventPath]);
  const externalBefore = snapshot();
  assert.equal(item(draftTarget).revision, externalDraft.targets[draftTarget]);
  confirm(externalReview, /conflict.*calendar_event/i);
  assert.deepEqual(snapshot(), externalBefore);
  const noConflict = draft([touch, b2], draftTarget);
  const staleReview = receipt(noConflict);
  const targetPath = pathFor("work-items", draftTarget);
  put(targetPath, readFileSync(join(vault, targetPath), "utf8") + "\nConcurrent edit.\n");
  const staleBefore = snapshot();
  confirm(staleReview, /stale revision.*stale_revisions/i);
  assert.deepEqual(snapshot(), staleBefore);
  const revisionReview = receipt(draft([touch, b2], draftTarget));
  setHours(windowed({ ...weekly, wednesday: hours(["10:00", "12:00"]) }), workSchedule.revision);
  const changedHours = snapshot();
  confirm(revisionReview, /stale revision/i);
  assert.deepEqual(snapshot(), changedHours);
  receipt(draft([touch, touch], draftTarget), /ambiguous TimeBlock UUID/i);
  assert.deepEqual(snapshot(), changedHours);
  console.log("PASS CLI Busy Event interleaving with unchanged WorkItem revision, stale WorkItem and WorkSchedule revisions, duplicate UUID rejection and zero partial writes");

  scenario("66-case3-explicit-slot");
  const caseTarget = id(303);
  native(caseTarget, ["status: todo", "tags: [case3]", "estimated_minutes: 60"]);
  native(id(305), ["status: completed", "tags: [case3]", "estimated_minutes: 60"]);
  event(id(304), timed("09:00", "10:00", spring, "-04:00"));
  setHours(windowed({ sunday: hours(["09:00", "11:00"]) }));
  const caseReport = exactReport("09:00", "11:00", spring, "-04:00");
  assert.equal(caseReport.total_available_minutes, 60);
  assert.deepEqual(caseReport.availability.available_slots, [timed("10:00", "11:00", spring, "-04:00")]);
  const beforeCase = snapshot();
  const caseReview = receipt(draft([change(id(306), caseTarget, caseReport.availability.available_slots[0])], caseTarget));
  assert.deepEqual(snapshot(), beforeCase);
  confirm(caseReview);
  assert.deepEqual(blocks(caseTarget).map(row => row.block.id), [id(306)]);
  assert.equal(dateReport(spring).total_available_minutes, 0);
  console.log("PASS Case 3 DST-date single slot via shared availability, preview leaves Vault identical, confirmation publishes one stable UUID");
} finally {
  if (child) {
    child.kill();
    await child.exited;
  }
  rmSync(scratch, { recursive: true, force: true });
}
