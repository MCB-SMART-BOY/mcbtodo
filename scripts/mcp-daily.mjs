// bun scripts/mcp-daily.mjs <bin-directory> [absolute-path-to-codex]
// Test only a disposable local home. The optional app-server probe uses no model.
import assert from "node:assert/strict";
import { appendFileSync, mkdirSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { cli, codex, home, run, mcb, start, stop, session, expected, show, date, init, probeCodex, cleanup } from "./mcp-session.mjs";

async function verify(rpc, send) {
  assert.equal((await rpc("initialize", init)).protocolVersion, init.protocolVersion);
  send({ method: "notifications/initialized" });
  const names = (await rpc("tools/list", {})).tools.map(t => t.name);
  assert(names.includes("daily_move") && names.includes("daily_review"));
  const call = async (name, args = {}, error) => {
    const result = await rpc("tools/call", { name, arguments: args });
    if (error) {
      assert.equal(result.isError, true);
      assert.match(result.content[0].text, error);
      return;
    }
    assert(!result.isError, name + ": " + result.content[0].text);
    assert.deepEqual(result.structuredContent, JSON.parse(result.content[0].text));
    return result.structuredContent;
  };
  const read = async target => (await call("daily_show", { target })).data;
  const note = await call("daily_capture", { title: "Draft" });
  const work = await call("daily_file", expected(note));
  const follow = await call("daily_add", { title: "Publish", after: [work.id] });
  assert.equal((await call("daily_why", { target: follow.id })).data.blockers[0].id, work.id);
  await call("daily_depend", { ...expected(work), prerequisite: follow.id }, /./);
  await call("daily_done", expected(follow), /./);
  const independent = await call("daily_undepend", { ...expected(follow), prerequisite: work.id });
  assert.equal(show(follow.id).item.blocked, false);
  await call("daily_depend", { ...expected(independent), prerequisite: work.id });
  assert.equal(show(follow.id).item.blocked, true);

  const due = await call("daily_due", { ...expected(work), date: "2026-12-18" });
  const first = await call("daily_schedule", { ...expected(due), start: "2026-12-18 09:00", end: "10:00" });
  const review = await call("daily_review", { date, limit: 1 });
  assert.equal(review.total, 2);
  const [row] = review.data.items;
  assert.equal(row.item.id, work.id);
  assert(row.yesterday && row.overdue && row.unscheduled);
  assert.deepEqual(row.previous, first.after);
  const rest = await call("daily_review", { date, version: review.version, offset: review.next_offset });
  assert.equal(rest.data.items[0].item.id, follow.id);
  console.log("Day review returned one overdue carryover, a blocked follow-up and stable paging.");

  const plan = { ...expected(first), original: row.previous, start: date + " 10:15", end: "11:15" };
  assert((await call("daily_preview_schedule", plan)).preview);
  assert.deepEqual(show(work.id).blocks[0].when, row.previous);
  const projects = join(home, ".mcbtodo/vault/projects");
  const project = readdirSync(projects).find(dir => !dir.startsWith("."));
  const file = join(projects, project, "units", work.id + ".md");
  appendFileSync(file, "\nHandwritten note from an external editor.\n");
  await call("daily_move", plan, /StaleRevision|[Rr]evision/);
  const observed = await read(work.id);
  assert.deepEqual(observed.blocks[0].when, row.previous);
  const moved = await call("daily_move", { ...plan, expected_revision: observed.revision });
  assert.equal((await call("daily_today", { date })).data.items[0].id, work.id);
  assert.deepEqual(show(work.id).blocks[0].when, moved.after);
  const empty = await call("daily_unschedule", { ...expected(moved), original: moved.after });
  assert.equal(show(work.id).blocks.length, 0);

  await stop();
  await start();
  const preview = await call("daily_preview_undo", expected(empty));
  assert(preview.preview && preview.undo.proof);
  assert.equal(preview.undo.field, "block");
  await call("daily_undo", expected(empty), /Missing proof/);
  await call("daily_undo", { ...expected(empty), proof: "0".repeat(64) }, /./);
  assert.equal(show(work.id).blocks.length, 0);
  const undo = await call("daily_undo", { ...expected(empty), proof: preview.undo.proof });
  assert.deepEqual(show(work.id).blocks[0].when, moved.after);
  mcb("due", work.id, "2026-12-21");
  await call("daily_edit", { ...expected(undo), title: "Obsolete revision" }, /StaleRevision|[Rr]evision/);
  const renamed = await call("daily_edit", {
    id: work.id, expected_revision: (await read(work.id)).revision, title: "Revised draft",
  });
  assert(readFileSync(file, "utf8").includes("Handwritten note from an external editor."));
  assert.equal(show(work.id).item.title, "Revised draft");
  const cleared = await call("daily_clear_due", expected(renamed));
  assert.equal(show(work.id).item.deadline, null);
  assert.equal((await call("daily_next")).data.items[0].id, work.id);
  const done = await call("daily_done", expected(cleared));
  assert.deepEqual(done.unlocked.map(w => w.id), [follow.id]);
  assert.equal(show(follow.id).item.blocked, false);
  const reopened = await call("daily_reopen", expected(done));
  assert.equal(show(follow.id).item.blocked, true);
  const again = await call("daily_done", expected(reopened));
  assert.deepEqual(again.unlocked.map(w => w.id), [follow.id]);
  mcb("validate");
  console.log("Stale move refused, restart + undo restored the block, completion and reopening updated the CLI.");
}

try {
  mcb("init");
  await start();
  const other = join(home, "other");
  mkdirSync(other);
  assert.equal(run("--vault", other, "mcp", "serve", "--allow-daily-writes").success, false);
  await session(cli, ["mcp", "serve"], async rpc => {
    const meta = { "io.modelcontextprotocol/protocolVersion": "2026-07-28",
      "io.modelcontextprotocol/clientCapabilities": {} };
    const { tools } = await rpc("tools/list", { _meta: meta });
    assert(tools.find(t => t.name === "daily_review")?.annotations.readOnlyHint);
    assert(tools.find(t => t.name === "daily_preview_undo")?.annotations.readOnlyHint);
    assert(!tools.find(t => t.name === "daily_add" || t.name === "daily_undo"));
    const denied = await rpc("tools/call", {
      _meta: meta, name: "daily_add", arguments: { title: "No" },
    }, true);
    assert.equal(denied.code, -32602);
    assert.equal(mcb("next", "--ids"), "");
    console.log("Default server refused direct edits. External Vault refused write delegation.");
  });
  await session(cli, ["mcp", "serve", "--allow-daily-writes"], verify);
  if (codex) {
    await probeCodex(async (_tools, call) => {
      const response = await call("daily_review", { date });
      assert.equal(response.structuredContent.data.items[0].item.title, "Publish");
      const edit = await call("daily_add", { title: "Proof of delegation" }, "mcbtodo_edits");
      assert(!edit.isError);
      assert.equal(show(edit.structuredContent.id).item.title, "Proof of delegation");
      console.log("Codex app-server read the day and added visible work via the separately delegated server. No model turn.");
    }, true);
  }
  console.log("MCP daily smoke passed");
} finally {
  await cleanup();
}
