// Shared by mcp-daily.mjs and mcp-plan.mjs. Only disposable workspaces.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { once } from "node:events";

const [path, codex] = Bun.argv.slice(2);
assert(path, "Pass the directory containing mcb and mcbtodo-daemon");
const bin = resolve(path);
const cli = join(bin, "mcb");
const home = mkdtempSync("/tmp/mcb-mcp-");
const env = { HOME: home, PATH: bin + ":/usr/bin:/bin", TZ: "UTC",
  XDG_CONFIG_HOME: join(home, ".config"), CODEX_HOME: join(home, ".codex") };
const options = { cwd: home, env };
const run = (...args) => Bun.spawnSync([cli, ...args], { ...options, timeout: 5000 });
const mcb = (...args) => {
  const result = run(...args);
  assert(result.success, args.join(" ") + "\n" + result.stderr);
  return result.stdout.toString();
};
let server;
async function start() {
  server = Bun.spawn([join(bin, "mcbtodo-daemon")], {
    ...options, stdin: "ignore", stdout: "ignore", stderr: "inherit",
  });
  for (let retry = 0; retry < 100; retry++) {
    if (run("next", "--ids").success) return;
    assert.equal(server.exitCode, null, "Daemon exited");
    await Bun.sleep(50);
  }
  assert.fail("Daemon not ready");
}
async function stop() {
  if (!server) return;
  server.kill();
  await server.exited;
  server = undefined;
}

async function session(cmd, args, exercise) {
  const proc = spawn(cmd, args, { ...options, stdio: ["pipe", "pipe", "inherit"] });
  const exited = once(proc, "close");
  const timeout = setTimeout(() => proc.kill("SIGKILL"), 40_000);
  const lines = createInterface({ input: proc.stdout })[Symbol.asyncIterator]();
  let nextId = 0;
  function send(request) {
    proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...request }) + "\n");
  }
  async function rpc(method, params, expectError = false) {
    const id = ++nextId;
    send({ method, params, id });
    for (;;) {
      const line = await lines.next();
      assert(!line.done, "Unexpected end of " + cmd + " during " + method);
      const message = JSON.parse(line.value);
      if (message.id === undefined) continue;
      assert.equal(message.id, id);
      assert.equal(!!message.error, expectError, JSON.stringify(message.error));
      return message.error ?? message.result;
    }
  }
  try {
    await exercise(rpc, send);
  } finally {
    proc.stdin.end();
    const shutdown = setTimeout(() => proc.kill(), 2000);
    const [code, signal] = await exited;
    clearTimeout(shutdown);
    clearTimeout(timeout);
    assert(!code && signal !== "SIGKILL", "Unexpected exit from " + cmd);
  }
}

const expected = ({ id, revision }) => ({ id, expected_revision: revision });
const show = id => JSON.parse(mcb("show", id, "--json")).data;
const date = "2026-12-19";
const init = { protocolVersion: "2025-11-25", capabilities: {},
  clientInfo: { name: "mcbtodo-smoke", version: "1" } };


async function probeCodex(exercise, delegated = false) {
  mkdirSync(env.CODEX_HOME, { mode: 0o700 });
  const config = [
    "check_for_update_on_startup = false",
    "[mcp_servers.mcbtodo]",
    "command = " + JSON.stringify(cli),
    'args = ["mcp", "serve"]',
    "env = { HOME = " + JSON.stringify(home) + " }",
  ];
  if (delegated) config.push(
    "[mcp_servers.mcbtodo_edits]",
    "command = " + JSON.stringify(cli),
    'args = ["mcp", "serve", "--allow-daily-writes"]',
    "env = { HOME = " + JSON.stringify(home) + " }",
  );
  writeFileSync(join(env.CODEX_HOME, "config.toml"), config.join("\n"));
  await session(resolve(codex), ["app-server"], async (rpc, send) => {
    await rpc("initialize", { clientInfo: init.clientInfo, capabilities: { experimentalApi: true } });
    send({ method: "initialized", params: {} });
    const { thread } = await rpc("thread/start", {
      ephemeral: true, cwd: home, approvalPolicy: "never", sandbox: "read-only", model: "gpt-5",
    });
    const threadId = thread.id;
    const inventory = await rpc("mcpServerStatus/list", { threadId, serverName: "mcbtodo" });
    const server = inventory.data.find(s => s.name === "mcbtodo");
    assert(server?.tools.daily_review, "Codex did not discover mcbtodo");
    assert(!server.tools.daily_done, "Codex probe must use the default permissions");
    await exercise(server.tools, (tool, args, service = "mcbtodo") =>
      rpc("mcpServer/tool/call", { threadId, server: service, tool, arguments: args }));
  });
}

async function cleanup() {
  await stop();
  rmSync(home, { recursive: true, force: true });
}

export { cli, codex, home, options, run, mcb, start, stop, session, expected, show, date, init, probeCodex, cleanup };
