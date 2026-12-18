// bun scripts/mcp-plan.mjs <bin-directory> [absolute-path-to-codex]
// One temporary Vault, no model turn. The optional Codex app-server does
// the drafting itself, with only the default MCP connection available.
import assert from "node:assert/strict";
import { appendFileSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  cli, codex, home, options, run, mcb, start, stop, session, show, date, init, probeCodex, cleanup,
} from "./mcp-session.mjs";

const read = (...args) => JSON.parse(mcb(...args, "--json"));
const inspect = id => read("plan", "show", id);
const publish = p => read("plan", "apply", p.id, "--proof", p.proof);
const restore = p => read("plan", "undo", p.id, "--proof", p.proof);
const snapshot = ids => ids.map(id => show(id).revision);
const cliDraft = edits => {
  const result = Bun.spawnSync([cli, "plan", "draft", "--stdin", "--json"], {
    ...options, stdin: Buffer.from(JSON.stringify(edits)), timeout: 5000,
  });
  assert(result.success, result.stderr.toString());
  return JSON.parse(result.stdout);
};
function denied(...args) {
  const result = run("plan", ...args);
  assert.equal(result.exitCode, 4, result.stderr.toString());
  assert(result.stderr.toString().includes("mcb plan show " + args[1]));
  assert.equal(result.stdout.length, 0);
}

async function agentDraft(call, [draft, verify, report]) {
  async function invoke(tool, args = {}) {
    const result = await call(tool, args);
    assert(!result.isError, JSON.stringify(result.content));
    return result.structuredContent;
  }
  const board = await invoke("daily_workbench", { date });
  const row = board.pending.find(r => r.item.id === draft);
  assert(row.yesterday && row.unscheduled);
  assert(board.ready.some(item => item.id === verify));
  assert(!board.ready.some(item => item.id === report));
  const target = id => ({ id, expected_revision: board.revisions[id] });
  const edits = [
    { action: "move", ...target(draft), original: row.previous, start: date + " 09:00", end: "10:00" },
    { action: "schedule", ...target(verify), start: date + " 09:30", end: "10:30" },
    { action: "due", ...target(report), date: "2026-12-21" },
  ];
  const plan = await invoke("daily_plan_draft", { edits });
  assert.equal(plan.status, "draft");
  assert.equal(plan.source, "MCP");
  assert.equal(plan.rows.length, 3);
  assert(plan.conflicts.length > 0);
  assert.equal((await invoke("daily_plan_show", { id: plan.id })).proof, plan.proof);
  assert((await invoke("daily_plan_list")).plans.some(p => p.id === plan.id));
  console.log("Agent proposed a move, a new block and a deadline. Preview detected an overlap.");
  return plan;
}

async function verify(ids) {
  let plan;
  await session(cli, ["mcp", "serve"], async (rpc, send) => {
    await rpc("initialize", init);
    send({ method: "notifications/initialized" });
    const names = (await rpc("tools/list", {})).tools.map(t => t.name);
    assert(names.includes("daily_plan_draft") && !names.includes("daily_edit"));
    for (const name of ["daily_plan_apply", "daily_plan_undo", "daily_plan_revise"]) {
      const denied = await rpc("tools/call", { name, arguments: {} }, true);
      assert.equal(denied.code, -32602);
    }
    const call = (name, args) => rpc("tools/call", { name, arguments: args });
    const rejected = await call("daily_plan_draft", {
      edits: [{ action: "clear_due", id: ids[0] }],
    });
    assert.equal(rejected.isError, true);
    assert.equal(mcb("plan", "list", "--ids"), "");
    if (!codex) plan = await agentDraft(call, ids);
  });
  if (codex) {
    await probeCodex(async (tools, call) => {
      assert(tools.daily_plan_draft && !tools.daily_plan_apply);
      plan = await agentDraft(call, ids);
    });
    console.log("Codex app-server inspected and drafted via the default connection. No model turn.");
  }
  return plan;
}

async function race(plan) {
  // Two real clients revise the same observed choice. Exactly one wins.
  const jobs = ["1,2", "2,3"].map(only => Bun.spawn([
    cli, "plan", "revise", plan.id, "--proof", plan.proof, "--only", only,
  ], { ...options, stdin: "ignore", stdout: "ignore", stderr: "pipe" }));
  const codes = await Promise.all(jobs.map(p => p.exited));
  assert.deepEqual(codes.sort(), [0, 4]);
  denied("apply", plan.id, "--proof", plan.proof);
  console.log("Concurrent revisions produced one accepted edit. The original approval was refused.");
}

async function largeBoard(template, workId) {
  // Use the daemon's native Markdown format, only changing the synthetic
  // identity and title. The resulting response needs several IPC frames.
  await stop();
  const source = readFileSync(template, "utf8");
  assert(source.includes(workId) && source.includes("# 核对记录"));
  const count = 160;
  const generated = new Set();
  for (let i = 0; i < count; i++) {
    const id = crypto.randomUUID();
    generated.add(id);
    writeFileSync(template.replace(workId, id),
      source.replaceAll(workId, id).replace("# 核对记录", "# Check " + i), { flag: "wx" });
  }
  await start();
  const board = read("workbench", "--date", date);
  assert(Buffer.byteLength(JSON.stringify(board)) > 65536);
  assert.equal(board.ready.filter(item => generated.has(item.id)).length, count);
  const ids = mcb("workbench", "--date", date, "--ids").trim().split("\n");
  assert.equal(new Set(ids).size, ids.length);
  for (const id of generated) assert(ids.includes(id));
  await session(cli, ["mcp", "serve"], async (rpc, send) => {
    await rpc("initialize", init);
    send({ method: "notifications/initialized" });
    const response = await rpc("tools/call", { name: "daily_workbench", arguments: { date } });
    const { schema, ...data } = board;
    assert.equal(schema, "mcb.workbench/v1");
    assert.deepEqual(response.structuredContent, data);
  });
  console.log("All 160 extra work items agreed across CLI and MCP on a multi-frame workbench.");
}

try {
  mcb("init");
  await start();
  assert(mcb("workbench", "--date", date).includes("mcb add"));
  const a = mcb("add", "整理评审结论", "--ids").trim();
  const b = mcb("add", "核对记录", "--ids").trim();
  const c = mcb("add", "发送报告", "--after", a, "--ids").trim();
  mcb("schedule", a, "2026-12-18T09:00", "10:00");
  const ids = [a, b, c];
  const before = snapshot(ids);
  const plan = await verify(ids);
  assert.deepEqual(snapshot(ids), before);
  await stop();
  await start();
  assert.equal(inspect(plan.id).proof, plan.proof);
  await race(plan);
  const current = inspect(plan.id);
  const revised = read("plan", "revise", plan.id, "--proof", current.proof,
    "--only", "1,2", "--time", "2", date + "T10:00", "11:00");
  assert.deepEqual(revised.rows.map(row => row.selected), [true, true, false]);
  assert.equal(revised.conflicts.length, 0);
  assert.deepEqual(snapshot(ids), before);
  assert.equal(publish(revised).status, "applied");
  const board = read("workbench", "--date", date);
  assert.equal(board.timeline.filter(item => [a, b].includes(item.id)).length, 2);
  assert.equal(show(a).blocks.length, 1);
  assert.equal(show(c).revision, before[2]);
  console.log("Human moved row 2, skipped the deadline and committed two conflict-free changes.");
  await stop();
  await start();
  assert.equal(restore(inspect(plan.id)).status, "undone");
  assert.deepEqual(snapshot(ids), before);
  console.log("Draft survived restart. After a second restart, batch undo restored both exact files.");

  const quick = read("plan", "draft",
    "--schedule", "整理评审结论", date + "T09:00", "10:00",
    "--schedule", "核对记录", date + "T09:30", "10:30",
    "--due", "发送报告", "2026-12-21");
  assert.deepEqual(quick.rows.map(r => r.id), ids);
  assert(quick.conflicts.length > 0);
  const preview = mcb("plan", "show", quick.id);
  assert(preview.includes("Time block") && preview.includes("Deadline"));
  assert(preview.includes("mcb plan apply " + quick.id + " --proof " + quick.proof));
  assert.deepEqual(snapshot(ids), before);

  const edits = [
    { action: "edit", target: a, title: "复核结论" },
    { action: "due", target: "核对记录", date },
  ];
  const draft = cliDraft(edits);
  const projects = join(home, ".mcbtodo/vault/projects");
  const project = readdirSync(projects).find(dir => !dir.startsWith("."));
  const file = join(projects, project, "units", b + ".md");
  appendFileSync(file, "\nIndependent edit.\n");
  denied("apply", draft.id, "--proof", draft.proof);
  assert.equal(show(a).revision, before[0]);
  const stale = inspect(draft.id);
  assert(stale.issues.length > 0);
  const partial = read("plan", "revise", stale.id, "--proof", stale.proof, "--only", "1");
  assert.equal(publish(partial).status, "applied");
  assert.equal(show(a).item.title, "复核结论");
  assert(readFileSync(file, "utf8").includes("Independent edit."));
  const later = cliDraft([{ action: "due", target: a, date }, edits[1]]);
  publish(later);
  const undo = inspect(later.id);
  const agenda = mcb("workbench", "--date", date);
  assert(agenda.includes("due " + date) && agenda.includes("mcb plan list"));
  const aRevision = show(a).revision;
  appendFileSync(file, "\nConcurrent note.\n");
  denied("undo", later.id, "--proof", undo.proof);
  assert.equal(show(a).revision, aRevision);
  assert(readFileSync(file, "utf8").includes("Concurrent note."));
  mcb("validate");
  console.log("External edit prevented publication. Dropping that row worked. A stale undo changed no file.");
  await largeBoard(file, b);
  console.log("MCP shared plan smoke passed");
} finally {
  await cleanup();
}
