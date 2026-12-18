import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  readlinkSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, posix, resolve } from "node:path";

const FIXTURE_DIR = import.meta.dir;
const SHA256_RE = /^[0-9a-f]{64}$/;

function sha256Bytes(data) {
  return createHash("sha256").update(data).digest("hex");
}

function sha256File(filePath) {
  return sha256Bytes(readFileSync(filePath));
}

function readJSON(filePath) {
  return JSON.parse(readFileSync(filePath, "utf8"));
}

function jsonLines(text) {
  return text
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
}

function normalizedTree(root, { excludeGit = false, excludeNames = new Set() } = {}, relDir = "") {
  const entries = readdirSync(join(root, relDir), { withFileTypes: true }).sort((a, b) =>
    a.name < b.name ? -1 : Number(a.name > b.name),
  );
  const files = {};
  for (const entry of entries) {
    if (excludeGit && entry.name === ".git") continue;
    if (excludeNames.has(entry.name)) continue;
    const relPath = relDir ? posix.join(relDir, entry.name) : entry.name;
    const fullPath = join(root, relPath);
    if (entry.isDirectory()) {
      Object.assign(files, normalizedTree(root, { excludeGit, excludeNames }, relPath));
    } else if (entry.isFile()) {
      files[relPath] = sha256File(fullPath);
    } else if (entry.isSymbolicLink()) {
      files[relPath] = `symlink:${readlinkSync(fullPath)}`;
    } else {
      throw new Error(`Unsupported file type at ${relPath}`);
    }
  }
  return files;
}

function normalizedTreeDigest(filesMap) {
  const lines = Object.keys(filesMap)
    .sort()
    .map((relPath) => `${relPath}\t${filesMap[relPath]}\n`)
    .join("");
  return sha256Bytes(Buffer.from(lines, "utf8"));
}

function gitEnv(isoDate) {
  return {
    PATH: process.env.PATH ?? "/usr/bin:/bin",
    HOME: "/nonexistent",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_AUTHOR_NAME: "mcbtodo-fixture",
    GIT_AUTHOR_EMAIL: "fixture@mcbtodo.invalid",
    GIT_COMMITTER_NAME: "mcbtodo-fixture",
    GIT_COMMITTER_EMAIL: "fixture@mcbtodo.invalid",
    GIT_AUTHOR_DATE: isoDate,
    GIT_COMMITTER_DATE: isoDate,
    NO_PROXY: "*",
    TZ: "UTC",
    LANG: "C.UTF-8",
  };
}

function runGit(cwd, args, isoDate = "2026-11-29T00:00:00Z", { expectedExit = 0 } = {}) {
  const res = Bun.spawnSync(
    [
      "git",
      "-c",
      "core.autocrlf=false",
      "-c",
      "core.filemode=false",
      "-c",
      "commit.gpgsign=false",
      "-c",
      "gc.auto=0",
      ...args,
    ],
    {
      cwd,
      env: gitEnv(isoDate),
      stdout: "pipe",
      stderr: "pipe",
      timeout: 20_000,
    },
  );
  const stdout = res.stdout.toString();
  const stderr = res.stderr.toString();
  assert.equal(
    res.exitCode,
    expectedExit,
    `git ${args.join(" ")} exited ${res.exitCode} (expected ${expectedExit}): ${stderr}`,
  );
  return { exitCode: res.exitCode, stdout: stdout.trimEnd(), stderr: stderr.trimEnd() };
}

function inspectGitRepo(repoDir) {
  const head = runGit(repoDir, ["rev-parse", "HEAD"]).stdout;
  const headTree = runGit(repoDir, ["rev-parse", "HEAD^{tree}"]).stdout;
  const commits = runGit(repoDir, ["rev-list", "--reverse", "HEAD"]).stdout.split("\n").filter(Boolean);
  const commitDetails = commits.map((sha) => {
    const rawCommit = runGit(repoDir, ["cat-file", "commit", sha]).stdout;
    const tree = runGit(repoDir, ["rev-parse", `${sha}^{tree}`]).stdout;
    const lsTree = runGit(repoDir, ["ls-tree", "-r", sha]).stdout;
    const blobs = {};
    for (const line of lsTree.split("\n").filter(Boolean)) {
      const [meta, path] = line.split("\t");
      const parts = meta.split(" ");
      blobs[path] = parts[2];
    }
    return {
      sha,
      tree_sha: tree,
      raw_commit_sha256: sha256Bytes(Buffer.from(rawCommit, "utf8")),
      blobs,
    };
  });
  return { head, head_tree: headTree, commits: commitDetails };
}

function materialize(outDir) {
  const target = resolve(outDir);
  if (existsSync(target) && readdirSync(target).length > 0) {
    throw new Error(`Destination directory must be empty or nonexistent: ${target}`);
  }
  mkdirSync(target, { recursive: true });

  for (const subdir of ["vault", "providers", "agent", "negative"]) {
    cpSync(join(FIXTURE_DIR, subdir), join(target, subdir), { recursive: true });
  }

  // Build deterministic local Git repository: atlas-cache (2 commits)
  const atlasDir = join(target, "repos/atlas-cache");
  mkdirSync(atlasDir, { recursive: true });
  runGit(atlasDir, ["init", "--initial-branch=main", "--object-format=sha1"], "2026-11-29T01:00:00Z");
  cpSync(join(FIXTURE_DIR, "git-sources/atlas-cache/commit-1"), atlasDir, { recursive: true });
  runGit(atlasDir, ["add", "-A"], "2026-11-29T01:00:00Z");
  runGit(
    atlasDir,
    ["commit", "-m", "feat(retry-backoff): add baseline retry policy"],
    "2026-11-29T01:00:00Z",
  );
  cpSync(join(FIXTURE_DIR, "git-sources/atlas-cache/commit-2"), atlasDir, { recursive: true });
  runGit(atlasDir, ["add", "-A"], "2026-11-29T02:00:00Z");
  runGit(
    atlasDir,
    ["commit", "-m", "feat(retry-backoff): add eviction-window jitter path"],
    "2026-11-29T02:00:00Z",
  );

  // Build deterministic local Git repository: boreal-ledger (1 commit with canary)
  const borealDir = join(target, "repos/boreal-ledger");
  mkdirSync(borealDir, { recursive: true });
  runGit(borealDir, ["init", "--initial-branch=main", "--object-format=sha1"], "2026-11-29T01:30:00Z");
  cpSync(join(FIXTURE_DIR, "git-sources/boreal-ledger/commit-1"), borealDir, { recursive: true });
  runGit(borealDir, ["add", "-A"], "2026-11-29T01:30:00Z");
  runGit(
    borealDir,
    ["commit", "-m", "chore(ledger): add synthetic retry-backoff canary"],
    "2026-11-29T01:30:00Z",
  );

  const files = normalizedTree(target, { excludeGit: true, excludeNames: new Set(["materialized-inventory.json"]) });
  const vaultFiles = normalizedTree(join(target, "vault"), {
    excludeNames: new Set([".mcbtodo-vault.lock"]),
  });
  const git = {
    "atlas-cache": inspectGitRepo(atlasDir),
    "boreal-ledger": inspectGitRepo(borealDir),
  };
  const inventory = {
    normalized_materialized_tree_sha256: normalizedTreeDigest(files),
    vault_tree_sha256: normalizedTreeDigest(vaultFiles),
    file_count: Object.keys(files).length,
    files,
    git,
  };
  writeFileSync(join(target, "materialized-inventory.json"), `${JSON.stringify(inventory, null, 2)}\n`);
  return inventory;
}

function scanForbidden(text, forbiddenList) {
  return forbiddenList.filter((needle) => text.includes(needle));
}

function isolatedEnv(tempHome, binDir) {
  return {
    HOME: tempHome,
    USERPROFILE: tempHome,
    XDG_CONFIG_HOME: join(tempHome, ".config"),
    XDG_DATA_HOME: join(tempHome, ".local/share"),
    XDG_RUNTIME_DIR: join(tempHome, "runtime"),
    DBUS_SESSION_BUS_ADDRESS: `unix:path=${join(tempHome, "runtime/no-session-bus")}`,
    PATH: `${binDir}:${process.env.PATH ?? "/usr/bin:/bin"}`,
    NO_PROXY: "*",
    LANG: "C.UTF-8",
    TZ: "UTC",
  };
}

function runCli(binDir, tempHome, args, { input, expectedExit = 0 } = {}) {
  const res = Bun.spawnSync([join(binDir, "mcbtodo"), ...args], {
    cwd: tempHome,
    env: isolatedEnv(tempHome, binDir),
    stdin: input === undefined ? "ignore" : Buffer.from(input),
    stdout: "pipe",
    stderr: "pipe",
    timeout: 20_000,
  });
  const stdout = res.stdout.toString();
  const stderr = res.stderr.toString();
  assert.equal(
    res.exitCode,
    expectedExit,
    `mcbtodo ${args.join(" ")} exited ${res.exitCode} (expected ${expectedExit}): ${stderr}`,
  );
  return { exitCode: res.exitCode, stdout, stderr };
}

function runMcp(binDir, tempHome, vaultPath, timezone, calls) {
  const input =
    calls
      .map(([id, method, name, args]) =>
        JSON.stringify({
          jsonrpc: "2.0",
          id,
          method,
          params: {
            _meta: {
              "io.modelcontextprotocol/protocolVersion": "2026-07-28",
              "io.modelcontextprotocol/clientCapabilities": {},
            },
            ...(name === undefined ? {} : { name, arguments: args }),
          },
        }),
      )
      .join("\n") + "\n";
  const res = runCli(binDir, tempHome, ["--vault", vaultPath, "--timezone", timezone, "mcp", "serve"], {
    input,
    expectedExit: 0,
  });
  const replies = jsonLines(res.stdout);
  assert.deepEqual(
    replies.map(({ id }) => id),
    calls.map(([id]) => id),
  );
  return Object.fromEntries(
    replies.map(({ id, result, error }) => [id, result?.structuredContent ?? result ?? error]),
  );
}

function parseMarkdownFrontMatter(filePath) {
  const raw = readFileSync(filePath, "utf8");
  const match = raw.match(/^---\r?\n([\s\S]*?)\r?\n---(\r?\n[\s\S]*|$)/);
  assert(match, `Missing YAML front matter in ${filePath}`);
  return {
    meta: Bun.YAML.parse(match[1]),
    body: match[2],
    raw,
    sha256: sha256Bytes(Buffer.from(raw, "utf8")),
  };
}

function verify({ binDir, outReport } = {}) {
  const manifest = readJSON(join(FIXTURE_DIR, "manifest.json"));
  const tempRoot = mkdtempSync(join(tmpdir(), "mcb-p7c5-"));
  const summary = {
    fixture: manifest.fixture,
    source_commit: manifest.source_commit,
    gates: {},
  };

  try {
    // Gate 1: Dual independent directory rebuild reproducibility
    const dirA = join(tempRoot, "rebuild-a");
    const dirB = join(tempRoot, "rebuild-b");
    const invA = materialize(dirA);
    const invB = materialize(dirB);
    assert.deepEqual(invA, invB, "Dual independent directory rebuilds diverged");
    assert.equal(
      invA.normalized_materialized_tree_sha256,
      manifest.digests.normalized_materialized_tree_sha256,
      "Materialized tree SHA-256 mismatch against manifest",
    );
    assert.equal(
      invA.vault_tree_sha256,
      manifest.digests.vault_tree_sha256,
      "Vault tree SHA-256 mismatch against manifest",
    );
    summary.gates.dual_directory_rebuild = {
      status: "passed",
      normalized_materialized_tree_sha256: invA.normalized_materialized_tree_sha256,
      vault_tree_sha256: invA.vault_tree_sha256,
      file_count: invA.file_count,
    };

    // Gate 2: Stable identities & raw byte digests
    for (const [relPath, expectedDigest] of Object.entries(manifest.digests.materialized_files_sha256)) {
      assert.equal(invA.files[relPath], expectedDigest, `Raw SHA-256 mismatch for ${relPath}`);
    }
    assert.equal(
      Object.keys(invA.files).length,
      Object.keys(manifest.digests.materialized_files_sha256).length,
      "Unexpected file count in materialized tree",
    );
    assert.equal(invA.git["atlas-cache"].commits.length, 2);
    assert.equal(invA.git["atlas-cache"].commits[0].sha, manifest.git_repositories["atlas-cache"].base_commit);
    assert.equal(invA.git["atlas-cache"].commits[1].sha, manifest.git_repositories["atlas-cache"].target_commit);
    assert.equal(invA.git["atlas-cache"].head, manifest.git_repositories["atlas-cache"].target_commit);
    assert.equal(invA.git["atlas-cache"].head_tree, manifest.git_repositories["atlas-cache"].target_tree);
    assert.deepEqual(
      invA.git["atlas-cache"].commits[1].blobs,
      manifest.git_repositories["atlas-cache"].target_blobs,
    );
    assert.equal(invA.git["boreal-ledger"].head, manifest.git_repositories["boreal-ledger"].head_commit);
    assert.equal(invA.git["boreal-ledger"].head_tree, manifest.git_repositories["boreal-ledger"].head_tree);

    summary.gates.stable_identities_and_raw_digests = {
      status: "passed",
      atlas_base_commit: invA.git["atlas-cache"].commits[0].sha,
      atlas_target_commit: invA.git["atlas-cache"].head,
      boreal_head_commit: invA.git["boreal-ledger"].head,
      verified_files: Object.keys(manifest.digests.materialized_files_sha256).length,
    };

    // Gate 3: Cross-artifact reference consistency, shared keywords, canaries, budgets
    const projectsById = new Map();
    for (const projectSpec of manifest.projects) {
      const parsed = parseMarkdownFrontMatter(join(dirA, projectSpec.path));
      assert.equal(parsed.meta.schema, "mcbtodo.project/v1");
      assert.equal(parsed.meta.id, projectSpec.id);
      assert.equal(parsed.sha256, projectSpec.raw_sha256);
      assert(parsed.raw.includes("retry-backoff"), `Project ${projectSpec.id} missing shared keyword`);
      projectsById.set(projectSpec.id, parsed);
    }
    const borealProject = projectsById.get(manifest.canaries.boreal_project_id);
    assert(borealProject.raw.includes(manifest.canaries.boreal_project_canary));

    const itemsById = new Map();
    for (const itemSpec of manifest.work_items) {
      const parsed = parseMarkdownFrontMatter(join(dirA, itemSpec.path));
      assert.equal(parsed.meta.schema, "mcbtodo.work-item/v2");
      assert.equal(parsed.meta.id, itemSpec.id);
      assert.equal(parsed.sha256, itemSpec.raw_sha256);
      assert.equal(parsed.meta.status, itemSpec.initial_status);
      assert.equal(parsed.meta.project_id ?? null, itemSpec.project_id);
      if (itemSpec.project_id !== null) {
        assert(projectsById.has(itemSpec.project_id), `Unknown project_id on ${itemSpec.id}`);
      }
      itemsById.set(itemSpec.id, parsed);
    }
    for (const itemSpec of manifest.work_items) {
      for (const prereq of itemSpec.depends_on) {
        assert(itemsById.has(prereq), `Missing depends_on ${prereq} on ${itemSpec.id}`);
      }
    }

    // Verify canary placement in Project B and Unassigned artifacts
    assert(itemsById.get("72000000-0000-4000-8000-000000000001").raw.includes(manifest.canaries.boreal_project_canary));
    assert(itemsById.get("72000000-0000-4000-8000-000000000002").raw.includes(manifest.canaries.boreal_project_canary));
    assert(itemsById.get("73000000-0000-4000-8000-000000000001").raw.includes(manifest.canaries.unassigned_item_canary));
    assert(
      readFileSync(join(dirA, "repos/boreal-ledger/src/retry_backoff.rs"), "utf8").includes(
        manifest.canaries.boreal_project_canary,
      ),
    );
    assert(
      readFileSync(join(dirA, "providers/github/issue-88-boreal.json"), "utf8").includes(
        manifest.canaries.boreal_project_canary,
      ),
    );
    assert(
      readFileSync(join(dirA, "providers/mcp/resource-boreal-canary.json"), "utf8").includes(
        manifest.canaries.boreal_project_canary,
      ),
    );

    // Verify GitHub Issue #142 references exact target commit, file path, and target WorkItem A1
    const issue142 = readJSON(join(dirA, "providers/github/issue-142.json"));
    assert.equal(issue142.http_status, 200);
    assert.equal(issue142.provenance.project_scope, manifest.target_project_id);
    assert(issue142.response.body.includes(manifest.git_repositories["atlas-cache"].target_commit));
    assert(issue142.response.body.includes("src/retry_backoff.rs"));
    assert(issue142.response.body.includes(manifest.target_work_item_id));

    // Verify real Git CLI can read exact pinned commit file bytes offline
    const gitShow = runGit(join(dirA, "repos/atlas-cache"), [
      "show",
      `${manifest.git_repositories["atlas-cache"].target_commit}:src/retry_backoff.rs`,
    ]).stdout;
    assert(gitShow.includes("compute_backoff_ms"));
    assert(gitShow.includes("eviction_window_ms"));

    // Verify AgentJob ContextSnapshot & Deterministic Plan Output
    const agentJobRaw = readFileSync(join(dirA, "agent/agent-job.json"), "utf8");
    const agentJob = JSON.parse(agentJobRaw);
    const snapshotBytes = Buffer.byteLength(JSON.stringify(agentJob.context_snapshot), "utf8");
    assert(
      agentJob.context_snapshot.items.length <= agentJob.context_budget.max_items,
      "ContextSnapshot exceeds max_items budget",
    );
    assert(snapshotBytes <= agentJob.context_budget.max_bytes, "ContextSnapshot exceeds max_bytes budget");
    assert.deepEqual(
      scanForbidden(agentJobRaw, manifest.agent_expectations.forbidden_egress_substrings),
      [],
      "Forbidden/canary content leaked into agent-job.json",
    );

    const byKind = Object.fromEntries(agentJob.context_snapshot.items.map((it) => [it.entity_ref.kind, it]));
    assert.equal(byKind.project.raw_sha256, projectsById.get(manifest.target_project_id).sha256);
    assert.equal(byKind.work_item.raw_sha256, itemsById.get(manifest.target_work_item_id).sha256);
    assert.equal(byKind.github_issue.raw_sha256, invA.files["providers/github/issue-142.json"]);
    assert.equal(byKind.git_commit.commit_sha, manifest.git_repositories["atlas-cache"].target_commit);
    assert.equal(byKind.external_resource.raw_sha256, invA.files["providers/mcp/resource-atlas-spec.json"]);

    const planOutputRaw = readFileSync(join(dirA, "agent/deterministic-plan-output.json"), "utf8");
    const planOutput = JSON.parse(planOutputRaw);
    const compactPlanBytes = Buffer.byteLength(JSON.stringify(planOutput), "utf8");
    assert(
      compactPlanBytes <= agentJob.execution_budget.max_output_bytes,
      `Deterministic Agent output (${compactPlanBytes} B) exceeds max_output_bytes (${agentJob.execution_budget.max_output_bytes} B)`,
    );
    assert.deepEqual(
      scanForbidden(planOutputRaw, manifest.agent_expectations.forbidden_egress_substrings),
      [],
      "Forbidden/canary content leaked into deterministic-plan-output.json",
    );
    assert.equal(
      planOutput.proposed_changeset.expected_revisions[manifest.target_work_item_id],
      itemsById.get(manifest.target_work_item_id).sha256,
    );
    assert.equal(planOutput.implementation_plan.target_commit, manifest.git_repositories["atlas-cache"].target_commit);

    summary.gates.reference_consistency = {
      status: "passed",
      context_snapshot_items: agentJob.context_snapshot.items.length,
      context_snapshot_compact_bytes: snapshotBytes,
      agent_output_compact_bytes: compactPlanBytes,
      forbidden_egress_hits: 0,
    };

    // Gate 4: Negative fixture & detector self-checks
    const authPolicy = Bun.TOML.parse(readFileSync(join(dirA, "agent/agents-policy-authorized.toml"), "utf8"));
    assert.equal(authPolicy.allow.length, 1);
    assert.equal(authPolicy.allow[0].capability, agentJob.capability);
    assert.equal(authPolicy.allow[0].revision, agentJob.authorized_revision);

    const unauthPolicy = Bun.TOML.parse(
      readFileSync(join(dirA, "negative/agents-policy-unauthorized.toml"), "utf8"),
    );
    assert.equal(unauthPolicy.allow ?? undefined, undefined, "Unauthorized policy must not declare allow grants");

    const wrongProject = readJSON(join(dirA, "negative/wrong-project-request.json"));
    assert.equal(wrongProject.requested_project_scope, manifest.target_project_id);
    for (const attempted of wrongProject.attempted_entities) {
      assert.notEqual(attempted.actual_project_scope, wrongProject.requested_project_scope);
    }

    const partialMissing = readJSON(join(dirA, "negative/partial-missing-input.json"));
    assert.equal(readJSON(join(dirA, "providers/github/issue-404-missing.json")).http_status, 404);
    assert.equal(readJSON(join(dirA, "providers/mcp/resource-missing.json")).error.code, -32002);
    // Real local Git check that the missing commit SHA fails cleanly
    runGit(
      join(dirA, "repos/atlas-cache"),
      ["rev-parse", "--verify", "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef^{commit}"],
      "2026-11-29T02:00:00Z",
      { expectedExit: 128 },
    );
    assert.equal(partialMissing.missing_inputs.length, 3);

    const overBudget = readJSON(join(dirA, "negative/over-budget-output.json"));
    const overBudgetBytes = Buffer.byteLength(JSON.stringify(overBudget.agent_output_budget_check.oversized_outputs_payload), "utf8");
    assert(
      overBudgetBytes > overBudget.agent_output_budget_check.configured_max_output_bytes,
      `Oversized sample (${overBudgetBytes} B) must exceed 4096 B`,
    );
    assert(
      overBudget.context_budget_check.requested_bytes > overBudget.context_budget_check.configured_max_bytes,
    );

    const staleCase = readJSON(join(dirA, "negative/stale-revision-changeset.json"));
    assert.equal(staleCase.actual_initial_revision, itemsById.get(manifest.target_work_item_id).sha256);
    assert.notEqual(staleCase.stale_expected_revision, staleCase.actual_initial_revision);

    // Positive detector self-test: injecting either canary MUST be caught
    const injectedBoreal = `${agentJobRaw}\n${manifest.canaries.boreal_project_canary}`;
    const injectedUnassigned = `${agentJobRaw}\n${manifest.canaries.unassigned_item_canary}`;
    assert(
      scanForbidden(injectedBoreal, manifest.agent_expectations.forbidden_egress_substrings).includes(
        manifest.canaries.boreal_project_canary,
      ),
    );
    assert(
      scanForbidden(injectedUnassigned, manifest.agent_expectations.forbidden_egress_substrings).includes(
        manifest.canaries.unassigned_item_canary,
      ),
    );

    summary.gates.negative_fixture_self_checks = {
      status: "passed",
      oversized_payload_bytes: overBudgetBytes,
      missing_git_commit_exit: 128,
      canary_detector_self_test: "caught_both_canaries",
    };

    // Gate 5: Live baseline mcbtodo CLI & MCP checks (optional unless --bin-dir provided)
    if (binDir) {
      const resolvedBin = realpathSync(binDir);
      const tempHome = join(tempRoot, "home");
      mkdirSync(join(tempHome, "runtime"), { recursive: true, mode: 0o700 });
      const vaultPath = join(dirA, "vault");
      const beforeVaultDigest = normalizedTreeDigest(
        normalizedTree(vaultPath, { excludeNames: new Set([".mcbtodo-vault.lock"]) }),
      );

      // 5.1 validate
      runCli(resolvedBin, tempHome, ["--vault", vaultPath, "--timezone", manifest.timezone, "validate"]);

      // 5.2 list-work-items --all-schemas
      const listRows = jsonLines(
        runCli(resolvedBin, tempHome, [
          "--vault",
          vaultPath,
          "--timezone",
          manifest.timezone,
          "vault",
          "list-work-items",
          "--all-schemas",
        ]).stdout,
      );
      assert.equal(listRows.length, manifest.work_items.length);
      const rowById = Object.fromEntries(listRows.map((r) => [r.id, r]));
      for (const spec of manifest.work_items) {
        const row = rowById[spec.id];
        assert(row, `Missing WorkItem ${spec.id} in CLI list-work-items`);
        assert.equal(row.project_id ?? null, spec.project_id);
        assert.equal(row.work_item.status, spec.initial_status);
        assert.equal(row.work_item.readiness.kind, spec.initial_readiness);
        assert.equal(row.revision, spec.raw_sha256);
      }

      // 5.3 Naive keyword search hits both projects + unassigned (proving collision trap)
      const naiveSearch = JSON.parse(
        runCli(resolvedBin, tempHome, [
          "--vault",
          vaultPath,
          "--timezone",
          manifest.timezone,
          "query",
          "--search",
          "retry-backoff",
          "--as-of",
          manifest.frozen_clock,
          "--json",
        ]).stdout,
      );
      const naiveIds = naiveSearch.groups.flatMap((g) => g.rows.map((i) => i.id)).sort();
      assert.deepEqual(naiveIds, manifest.query_expectations.unscoped_retry_backoff_ids.toSorted());

      // 5.4 Project-A-scoped query isolates ONLY Project A items
      const scopedQuery = JSON.stringify({
        version: 1,
        filter: {
          op: "and",
          args: [
            { op: "project", test: { op: "is", value: manifest.target_project_id } },
            { op: "text", value: "retry-backoff" },
          ],
        },
        sort: [{ by: "priority", direction: "desc" }],
        limit: 20,
      });
      const scopedResult = JSON.parse(
        runCli(resolvedBin, tempHome, [
          "--vault",
          vaultPath,
          "--timezone",
          manifest.timezone,
          "query",
          "--query-json",
          scopedQuery,
          "--as-of",
          manifest.frozen_clock,
          "--json",
        ]).stdout,
      );
      const scopedIds = scopedResult.groups.flatMap((g) => g.rows.map((i) => i.id)).sort();
      assert.deepEqual(scopedIds, manifest.query_expectations.project_a_retry_backoff_ids.toSorted());

      // 5.5 Read-only MCP serve check + zero writes before approval
      const mcpReplies = runMcp(resolvedBin, tempHome, vaultPath, manifest.timezone, [
        ["tools", "tools/list"],
        ["projects", "tools/call", "list_projects", {}],
        ["items", "tools/call", "list_work_items", {}],
        ["target", "tools/call", "get_work_item", { id: manifest.target_work_item_id }],
        ["scoped", "tools/call", "query_work_items", { query_json: scopedQuery, as_of: manifest.frozen_clock }],
      ]);
      assert.deepEqual(
        mcpReplies.projects.projects.map((p) => p.id).sort(),
        manifest.projects.map((p) => p.id).sort(),
      );
      assert.equal(mcpReplies.items.work_items.length, manifest.work_items.length);
      assert.equal(mcpReplies.target.work_item.id, manifest.target_work_item_id);
      assert.equal(mcpReplies.target.work_item.revision, itemsById.get(manifest.target_work_item_id).sha256);
      assert.deepEqual(
        mcpReplies.scoped.groups.flatMap((g) => g.rows.map((i) => i.id)).sort(),
        manifest.query_expectations.project_a_retry_backoff_ids.toSorted(),
      );

      const afterReadOnlyDigest = normalizedTreeDigest(
        normalizedTree(vaultPath, { excludeNames: new Set([".mcbtodo-vault.lock"]) }),
      );
      assert.equal(afterReadOnlyDigest, beforeVaultDigest, "Read-only CLI/MCP checks mutated Vault bytes");

      // 5.6 Throwaway copy: stale revision rejection (zero writes) + matching revision completion unblocks A3
      const writeCopy = join(tempRoot, "write-copy-vault");
      cpSync(vaultPath, writeCopy, { recursive: true });
      const beforeStaleDigest = normalizedTreeDigest(
        normalizedTree(writeCopy, { excludeNames: new Set([".mcbtodo-vault.lock"]) }),
      );

      // Stale revision must fail with non-zero exit and zero writes
      const staleRes = runCli(
        resolvedBin,
        tempHome,
        [
          "--vault",
          writeCopy,
          "--timezone",
          manifest.timezone,
          "vault",
          "set-work-item-status",
          "--id",
          manifest.target_work_item_id,
          "--revision",
          staleCase.stale_expected_revision,
          "--status",
          staleCase.attempted_status,
        ],
        { expectedExit: 1 },
      );
      const afterStaleDigest = normalizedTreeDigest(
        normalizedTree(writeCopy, { excludeNames: new Set([".mcbtodo-vault.lock"]) }),
      );
      assert.equal(afterStaleDigest, beforeStaleDigest, "Stale revision attempt mutated Vault bytes");

      // Matching revision completion transitions A1 -> completed, unblocks A3 -> ready, keeps Project B & U1 untouched
      runCli(resolvedBin, tempHome, [
        "--vault",
        writeCopy,
        "--timezone",
        manifest.timezone,
        "vault",
        "set-work-item-status",
        "--id",
        manifest.target_work_item_id,
        "--revision",
        staleCase.actual_initial_revision,
        "--status",
        "completed",
      ]);

      const postRows = Object.fromEntries(
        jsonLines(
          runCli(resolvedBin, tempHome, [
            "--vault",
            writeCopy,
            "--timezone",
            manifest.timezone,
            "vault",
            "list-work-items",
            "--all-schemas",
          ]).stdout,
        ).map((r) => [r.id, r]),
      );
      assert.equal(postRows[manifest.target_work_item_id].work_item.status, "completed");
      assert.notEqual(postRows[manifest.target_work_item_id].revision, staleCase.actual_initial_revision);
      assert.equal(postRows["71000000-0000-4000-8000-000000000003"].work_item.readiness.kind, "ready");
      // Project B & Unassigned documents remain byte-identical
      for (const untouchedId of [
        "72000000-0000-4000-8000-000000000001",
        "72000000-0000-4000-8000-000000000002",
        "73000000-0000-4000-8000-000000000001",
      ]) {
        assert.equal(postRows[untouchedId].revision, itemsById.get(untouchedId).sha256);
      }

      summary.gates.baseline_product_cli_mcp_checks = {
        status: "passed",
        bin_dir: resolvedBin,
        validate_exit: 0,
        naive_keyword_matches: naiveIds.length,
        project_a_scoped_matches: scopedIds.length,
        pre_approval_vault_tree_sha256: afterReadOnlyDigest,
        stale_revision_exit: staleRes.exitCode,
        stale_revision_stderr: staleRes.stderr.trim(),
        post_complete_a1_revision: postRows[manifest.target_work_item_id].revision,
        post_complete_a3_readiness: postRows["71000000-0000-4000-8000-000000000003"].work_item.readiness.kind,
      };
    } else {
      summary.gates.baseline_product_cli_mcp_checks = {
        status: "skipped",
        reason: "Pass --bin-dir <target/debug> to execute live baseline CLI and MCP checks",
      };
    }

    if (outReport) {
      writeFileSync(resolve(outReport), `${JSON.stringify(summary, null, 2)}\n`);
    }
    console.log(JSON.stringify(summary, null, 2));
  } finally {
    rmSync(tempRoot, { recursive: true, force: true });
  }
}

function usage() {
  console.error(
    [
      "Usage:",
      "  bun tests/fixtures/phase7-case5/verify.mjs materialize <OUT_DIR>",
      "  bun tests/fixtures/phase7-case5/verify.mjs tree <ROOT> [--exclude-git]",
      "  bun tests/fixtures/phase7-case5/verify.mjs verify [--bin-dir <DIR>] [--out <REPORT_JSON>]",
    ].join("\n"),
  );
  process.exitCode = 2;
}

const [cmd, ...rest] = process.argv.slice(2);
if (cmd === "materialize") {
  if (rest.length !== 1) {
    usage();
  } else {
    const inv = materialize(rest[0]);
    console.log(JSON.stringify(inv, null, 2));
  }
} else if (cmd === "tree") {
  if (rest.length < 1 || rest.length > 2) {
    usage();
  } else {
    const excludeGit = rest.includes("--exclude-git");
    const files = normalizedTree(realpathSync(rest[0]), { excludeGit });
    console.log(
      JSON.stringify(
        {
          normalized_tree_sha256: normalizedTreeDigest(files),
          file_count: Object.keys(files).length,
          files,
        },
        null,
        2,
      ),
    );
  }
} else if (cmd === "verify") {
  let binDir;
  let outReport;
  for (let i = 0; i < rest.length; i++) {
    if (rest[i] === "--bin-dir") {
      binDir = rest[++i];
    } else if (rest[i] === "--out") {
      outReport = rest[++i];
    } else {
      usage();
      process.exit(2);
    }
  }
  verify({ binDir, outReport });
} else {
  usage();
}
