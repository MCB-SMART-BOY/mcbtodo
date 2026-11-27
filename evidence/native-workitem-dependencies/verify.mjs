// Run from the repository root with Bun and tmux on Linux.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { appendFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { spawn, spawnSync } from "node:child_process";

const output = resolve(process.argv[2] ?? mkdtempSync("/tmp/mcbtodo-dependency-evidence-"));
mkdirSync(output, { recursive: true });
const bin = resolve(process.argv[3] ?? "target/debug");
const cliBin = join(bin, "mcbtodo");
const daemonBin = join(bin, "mcbtodo-daemon");
const p1 = "10000000-0000-4000-8000-000000000001";
const p2 = "10000000-0000-4000-8000-000000000002";
const before = "10000000-0000-4000-8000-000000000003";
const missing = "10000000-0000-4000-8000-000000000004";
const legacyTask = "10000000-0000-4000-8000-000000000005";
const legacyUnit = "10000000-0000-4000-8000-000000000006";
const beforeTitle = "Review research data";
const afterTitle = "Submit manuscript";
const quoted = (word) => `'${word.replaceAll("'", "'\\''")}'`;
const commandText = (binary, args) => [binary, ...args].map(quoted).join(" ");
const sha256 = (contents) => createHash("sha256").update(contents).digest("hex");

async function wait(label, predicate) {
  const deadline = Date.now() + 8000;
  do {
    const value = predicate();
    if (value) return value;
    await Bun.sleep(20);
  } while (Date.now() < deadline);
  throw new Error(`Timed out waiting for ${label}`);
}

function inventory(root, include = () => true, path = root) {
  return readdirSync(path, { withFileTypes: true })
    .sort((a, b) => a.name.localeCompare(b.name))
    .flatMap((entry) => {
      const full = join(path, entry.name);
      if (entry.isDirectory()) return inventory(root, include, full);
      if (!include(entry.name)) return [];
      const stat = statSync(full, { bigint: true });
      return [[relative(root, full), sha256(readFileSync(full)), String(stat.ino), String(stat.mtimeNs)]];
    });
}

async function verify(route) {
  const home = mkdtempSync("/tmp/mcbtodo-dep-home-");
  const daemonRoute = route === "default-daemon";
  const vault = join(home, daemonRoute ? ".mcbtodo/vault" : "external-vault");
  const socket = join(home, "pty.sock");
  // A minimal child environment also isolates display, user service and agent settings.
  const env = { HOME: home, PATH: "/usr/bin:/bin", LANG: "C.UTF-8", TERM: "xterm-256color", NO_COLOR: "1" };
  const selectedVault = daemonRoute ? [] : ["--vault", vault];
  const trace = (text) => appendFileSync(join(output, `${route}.commands.log`), `${text}\n`);
  trace(`HOME=${home}\nVAULT=${vault}\nROUTE=${route}`);
  function unchanged(expected, label) {
    const current = inventory(vault);
    assert.deepEqual(current, expected);
    trace(`${label} preserved Vault file hashes, inodes and mtimes. Inventory SHA-256 before=${sha256(JSON.stringify(expected))} after=${sha256(JSON.stringify(current))}`);
  }
  function cli(args, code = 0, diagnostic) {
    const fullArgs = [...selectedVault, ...args];
    const res = spawnSync(cliBin, fullArgs, { env, encoding: "utf8" });
    trace(`$ ${commandText(cliBin, fullArgs)}\n${res.stdout}${res.stderr}[exit ${res.status}]`);
    assert.equal(res.status, code, `${fullArgs.join(" ")}\n${res.stderr}`);
    if (diagnostic) assert.match(res.stderr, diagnostic);
    return res.stdout.trim();
  }
  function tmux(...args) {
    const res = spawnSync("tmux", ["-f", "/dev/null", "-S", socket, ...args], { env, encoding: "utf8" });
    if (res.status !== 0) throw new Error(res.stderr);
    return res.stdout.trimEnd();
  }
  function item(id) {
    const row = JSON.parse(cli(["vault", "list-work-items", "--id", id]));
    assert.equal(row.id, id);
    assert.equal(row.revision, sha256(readFileSync(row.source_path)));
    return row;
  }
  function readiness(row, project, kind, ids = []) {
    assert.equal(row.project_id, project);
    assert.equal(row.depth, 1);
    assert.equal(row.work_item.parent_id, null);
    assert.equal(row.work_item.readiness.kind, kind);
    assert.deepEqual(row.work_item.readiness.prerequisite_ids ?? [], ids);
    assert.equal(row.blocked, kind === "blocked");
  }
  function edit(operation, id, revision, prerequisite, code, diagnostic) {
    const args = ["vault", `${operation}-work-item-dependency`, "--id", id, "--revision", revision];
    if (prerequisite !== undefined) args.push("--prerequisite", prerequisite);
    const original = code ? inventory(vault) : null;
    const result = cli(args, code, diagnostic);
    if (code) {
      unchanged(original, `${operation} rejection`);
      return;
    }
    const current = item(id);
    assert.equal(result, `${id} ${current.revision}`);
    return current;
  }
  async function tui(name, exercise) {
    const screenLog = join(output, `${route}.${name}.pty.txt`);
    const rawLog = join(output, `${route}.${name}.pty.raw`);
    const args = [...selectedVault, "tui", "--date", "2026-11-25"];
    tmux("new-session", "-d", "-s", name, "-x", "300", "-y", "24", "/bin/bash --noprofile --norc");
    tmux("set-option", "-t", name, "remain-on-exit", "on");
    tmux("pipe-pane", "-O", "-t", name, `cat > ${quoted(rawLog)}`);
    const capture = () => tmux("capture-pane", "-pt", name);
    const record = (text) => appendFileSync(screenLog, `${text}\n`);
    const type = (text) => {
      record(`> type ${JSON.stringify(text)}`);
      tmux("send-keys", "-t", name, "-l", text);
    };
    const enter = () => tmux("send-keys", "-t", name, "Enter");
    async function screen(marker, matches = (contents) => contents.includes(marker)) {
      try {
        const frame = await wait(marker, () => {
          const contents = capture();
          return matches(contents) ? contents : null;
        });
        record(`\n[screen contains ${JSON.stringify(marker)}]\n${frame}`);
        return frame;
      } catch (error) {
        record(`\n[timeout ${JSON.stringify(marker)}]\n${capture()}`);
        throw error;
      }
    }
    const input = (text) => { type(text); enter(); };
    async function pick(id, title) {
      input(`:search ${id}`);
      await screen(`picker selected ${title}`, (contents) =>
        contents.includes("┌ Picker") &&
        contents.split("\n").some((line) => line.startsWith("│›") && line.includes(title)));
      enter();
      await screen(`outline selected ${title}`, (contents) =>
        contents.includes("jk move") &&
        contents.split("\n").some((line) => line.startsWith("│›") && line.includes(title)));
    }
    type(`exec ${commandText(cliBin, args)}`);
    enter();
    trace(`PTY $ ${commandText(cliBin, args)} (${name})`);
    await screen("Month");
    await exercise({ screen, type, enter, input, pick });
    type("q");
    await wait("PTY exit", () => tmux("display-message", "-pt", name, "#{pane_dead}") === "1");
    const exit = tmux("display-message", "-pt", name, "#{pane_dead_status}");
    trace(`PTY ${name} [exit ${exit}]`);
    record(`[exit ${exit}]`);
    assert.equal(exit, "0");
  }

  let daemon;
  let daemonExit;
  try {
    if (daemonRoute) {
      cli(["init"]);
      trace(`$ ${quoted(daemonBin)} (isolated foreground daemon)`);
      daemon = spawn(daemonBin, [], { env, stdio: ["ignore", "pipe", "pipe"] });
      daemonExit = new Promise((done, reject) => {
        daemon.once("error", reject);
        daemon.once("exit", (code, signal) => {
          trace(`daemon [exit ${code ?? signal}]`);
          done();
        });
      });
      for (const stream of [daemon.stdout, daemon.stderr]) {
        stream.on("data", (bytes) => appendFileSync(join(output, "default-daemon.service.log"), bytes));
      }
      await wait("default daemon", () => spawnSync(cliBin, ["timer", "status"], { env }).status === 0);
      cli(["timer", "status"]);
    } else {
      mkdirSync(vault);
    }
    cli(["vault", "create-project", "--id", p1, "--slug", "data", "--title", "Data Laboratory"]);
    cli(["vault", "create-project", "--id", p2, "--slug", "publication", "--title", "Publication"]);
    cli(["vault", "create-work-item", "--id", before, "--project", p1, "--title", beforeTitle]);
    cli(["vault", "capture", "--id", legacyTask, "--project", p1, "--title", "Legacy Task"]);
    cli(["vault", "create-work-unit", "--id", legacyUnit, "--project", p1, "--task", legacyTask, "--title", "Legacy WorkUnit"]);
    const legacy = inventory(vault, (file) => file.endsWith(".md"));
    const events = cli(["vault", "completion-events"]);
    assert.equal(events, "");

    await tui("create", async ({ screen, input, pick }) => {
      await pick(p2, "Publication");
      input(":create work-item");
      await screen("New workitem in Project · Publication");
      input(afterTitle);
      await screen("WorkItem saved");
    });
    const items = cli(["vault", "list-work-items"]).split("\n").map(JSON.parse);
    assert.equal(items.length, 2);
    const after = items.find((row) => row.title === afterTitle).id;
    const original = item(after);
    readiness(item(before), p1, "ready");
    readiness(original, p2, "ready");
    const added = edit("add", after, original.revision, before);
    assert.notEqual(added.revision, original.revision);
    assert.deepEqual(added.work_item.depends_on, [before]);
    readiness(added, p2, "blocked", [before]);
    edit("add", before, item(before).revision, after, 1, /dependency cycle/);
    edit("remove", after, original.revision, before, 1, /revision/i);
    edit("add", after, added.revision, before, 1, /more than once/);
    edit("add", after, added.revision, after, 1, /itself/);
    edit("add", after, added.revision, missing, 1, /missing WorkItem prerequisite/);
    edit("add", after, added.revision, p1, 1, /missing WorkItem prerequisite/);
    edit("add", after, added.revision, "invalid", 2, /invalid/i);
    edit("add", after, added.revision, undefined, 2, /--prerequisite/);

    if (daemon) {
      const competingHome = join(home, "competing-writer");
      mkdirSync(competingHome);
      await tui("stale", async ({ screen, type, enter, pick }) => {
        await pick(after, afterTitle);
        type(`:work-item remove-dependency ${before}`);
        await screen(`:work-item remove-dependency ${before}`);
        // Stop the fixture service so its watcher can't refresh the displayed
        // revision while a second writer makes the intervening change.
        assert.ok(daemon.kill("SIGSTOP"));
        let frozen;
        try {
          await wait("daemon stopped", () => /^State:\s+T/m.test(readFileSync(`/proc/${daemon.pid}/status`, "utf8")));
          const concurrent = ["--vault", vault, "vault", "set-work-item-estimate", "--id", after, "--revision", added.revision, "--minutes", "45"];
          const res = spawnSync(cliBin, concurrent, { env: { ...env, HOME: competingHome }, encoding: "utf8" });
          trace(`$ HOME=${quoted(competingHome)} ${commandText(cliBin, concurrent)}\n${res.stdout}${res.stderr}[exit ${res.status}]`);
          assert.equal(res.status, 0, res.stderr);
          frozen = inventory(vault);
          enter();
          await Bun.sleep(100);
        } finally {
          assert.ok(daemon.kill("SIGCONT"));
        }
        await screen("WorkItem update failed · Revision changed");
        unchanged(frozen, "TUI stale rejection");
        const current = item(after);
        assert.notEqual(current.revision, added.revision);
        assert.equal(current.work_item.estimated_minutes, 45);
        readiness(current, p2, "blocked", [before]);
      });
    }

    await tui("remove-readd", async ({ screen, input, pick }) => {
      await pick(after, afterTitle);
      await screen(`! ${afterTitle}`);
      input(`:work-item remove-dependency ${before}`);
      await screen("WorkItem · prerequisite absent");
      await screen(`›   ${afterTitle}`);
      readiness(item(after), p2, "ready");
      input(`:work-item add-dependency ${before}`);
      await screen("WorkItem · prerequisite added");
      await screen(`! ${afterTitle}`);
      const frozen = inventory(vault);
      await pick(before, beforeTitle);
      input(`:work-item add-dependency ${after}`);
      await screen("dependency cycle");
      unchanged(frozen, "TUI cycle rejection");
      input(":work-item add-dependency invalid");
      await screen("UUID");
      input(`:work-item add-dependency ${missing}`);
      await screen("missing WorkItem prerequisite");
      unchanged(frozen, "TUI UUID rejections");
      await pick(after, afterTitle);
      input(`:work-item remove-dependency ${before}`);
      await screen("WorkItem · prerequisite absent");
      await screen(`›   ${afterTitle}`);
    });

    const removed = item(after);
    readiness(removed, p2, "ready");
    assert.notEqual(removed.revision, added.revision);
    assert.deepEqual(removed.work_item.depends_on ?? [], []);
    const beforeNoOp = inventory(vault);
    assert.equal(edit("remove", after, removed.revision, before).revision, removed.revision);
    unchanged(beforeNoOp, "No-op removal");

    let mixed = removed;
    for (const id of [legacyTask, legacyUnit]) mixed = edit("add", after, mixed.revision, id);
    readiness(mixed, p2, "blocked", [legacyTask, legacyUnit]);
    for (const id of [legacyTask, legacyUnit]) mixed = edit("remove", after, mixed.revision, id);
    readiness(mixed, p2, "ready");
    assert.equal(mixed.revision, removed.revision);
    await tui("reopen", async ({ pick, screen }) => {
      await pick(after, afterTitle);
      const frame = await screen(afterTitle);
      assert.ok(!frame.includes(`! ${afterTitle}`));
    });
    readiness(item(after), p2, "ready");
    cli(["validate"]);
    const isLegacyMarkdown = ([file]) => !file.startsWith("work-items/");
    assert.deepEqual(inventory(vault, (file) => file.endsWith(".md")).filter(isLegacyMarkdown), legacy.filter(isLegacyMarkdown));
    assert.equal(cli(["vault", "completion-events"]), events);
    trace("Legacy Markdown hashes, inodes and mtimes unchanged. Completion export unchanged.");
  } finally {
    try { tmux("kill-server"); } catch { /* no server was started */ }
    if (daemon) {
      daemon.kill();
      await daemonExit;
    }
  }
}

console.log(`Evidence: ${output}`);
for (const route of ["explicit-vault", "default-daemon"]) {
  await verify(route);
  console.log(`${route}: passed`);
}
