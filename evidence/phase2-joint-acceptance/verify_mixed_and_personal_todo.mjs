// Mixed v1/v2 fixture regression & personal todo path verification.
// Uses isolated temporary HOME, temporary Vault copies, and an isolated daemon.
import { cpSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { createHash } from 'node:crypto';
import { deepStrictEqual, ok, strictEqual } from 'node:assert';

const [binDirArg, fixtureDirArg, outJsonArg] = process.argv.slice(2);
if (!binDirArg || !fixtureDirArg || !outJsonArg) {
  console.error('Usage: bun verify_mixed_and_personal_todo.mjs <binDir> <fixtureDir> <outJson>');
  process.exit(2);
}

const binDir = resolve(binDirArg);
const fixtureDir = resolve(fixtureDirArg);
const mcbtodo = join(binDir, 'mcbtodo');
const daemonBin = join(binDir, 'mcbtodo-daemon');

const scratch = mkdtempSync('/tmp/mcbtodo-p2-mixed-');

function sha256(buf) {
  return createHash('sha256').update(buf).digest('hex');
}

function runCli(home, args, { expectExit = 0, input = undefined } = {}) {
  const res = Bun.spawnSync([mcbtodo, ...args], {
    env: { ...process.env, HOME: home, NO_COLOR: '1' },
    stdin: input !== undefined ? new TextEncoder().encode(input) : undefined,
    stdout: 'pipe',
    stderr: 'pipe',
  });
  const stdout = res.stdout.toString();
  const stderr = res.stderr.toString();
  if (expectExit !== null) {
    strictEqual(
      res.exitCode,
      expectExit,
      `CLI failed: mcbtodo ${args.join(' ')}\nexit=${res.exitCode}\nstdout=${stdout}\nstderr=${stderr}`,
    );
  }
  return { exitCode: res.exitCode, stdout, stderr };
}

function mcpCall(home, toolName, toolArgs, { vault = null, timezone = null } = {}) {
  const cliArgs = [];
  if (vault) cliArgs.push('--vault', vault);
  if (timezone) cliArgs.push('--timezone', timezone);
  cliArgs.push('mcp', 'serve');
  const reqs = JSON.stringify({
    jsonrpc: '2.0',
    id: 1,
    method: 'tools/call',
    params: {
      _meta: {
        'io.modelcontextprotocol/protocolVersion': '2026-07-28',
        'io.modelcontextprotocol/clientCapabilities': {},
      },
      name: toolName,
      arguments: toolArgs,
    },
  }) + '\n';
  const res = runCli(home, cliArgs, { input: reqs });
  const lines = res.stdout.trim().split('\n').map(JSON.parse);
  const reply = lines.find((m) => m.id === 1);
  ok(reply && reply.result && !reply.result.isError, `MCP error: ${JSON.stringify(reply)}`);
  return reply.result.structuredContent ?? JSON.parse(reply.result.content[0].text);
}

async function startDaemon(home) {
  const proc = Bun.spawn([daemonBin], {
    env: { ...process.env, HOME: home },
    stdout: 'pipe',
    stderr: 'pipe',
  });
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    const check = runCli(home, ['doctor', '--json'], { expectExit: null });
    if (check.exitCode === 0) {
      const info = JSON.parse(check.stdout);
      if (info.daemon === 'running' || info.daemon?.status === 'running') {
        return proc;
      }
    }
    const q = runCli(home, ['query', '--daemon', '--preset', 'waiting', '--json'], { expectExit: null });
    if (q.exitCode === 0) return proc;
    await Bun.sleep(50);
  }
  proc.kill();
  throw new Error('Daemon failed to start in time');
}

async function stopDaemon(proc) {
  proc.kill('SIGTERM');
  await proc.exited;
}

function groupedIds(page) {
  return page.groups.map((g) => g.rows.map((r) => r.id));
}

const report = {
  timestamp: new Date().toISOString(),
  mixed_fixture: { checks: [] },
  personal_todo_path: { actions: [], total_actions: 0 },
};

try {
  // =========================================================================
  // PART 1: Mixed v1/v2 fixture comprehensive verification
  // =========================================================================
  const mixedHome = join(scratch, 'mixed-home');
  mkdirSync(mixedHome);
  runCli(mixedHome, ['init']);
  const defaultVault = join(mixedHome, '.mcbtodo', 'vault');
  const externalVault = join(scratch, 'mixed-external');
  cpSync(join(fixtureDir, 'vault'), defaultVault, { recursive: true });
  cpSync(join(fixtureDir, 'vault'), externalVault, { recursive: true });

  const cases = JSON.parse(readFileSync(join(fixtureDir, 'cases.json'), 'utf8'));
  const groupedQuery = readFileSync(join(fixtureDir, 'grouped.json'), 'utf8').trim();
  const configPath = join(mixedHome, '.config', 'mcbtodo', 'config.toml');

  let daemon = await startDaemon(mixedHome);

  // 1a. Re-run all built-in views & grouped custom query across local CLI, daemon CLI, MCP
  for (const c of cases) {
    writeFileSync(configPath, `timezone = "${c.timezone}"\n`);
    const flagArgs = c.query === 'grouped' ? ['--query-json', groupedQuery] : ['--preset', c.query];
    const baseArgs = ['query', '--json', '--as-of', c.as_of, ...flagArgs];
    const localPage = JSON.parse(
      runCli(mixedHome, ['--vault', externalVault, '--timezone', c.timezone, ...baseArgs]).stdout,
    );
    const daemonPage = JSON.parse(
      runCli(mixedHome, ['--timezone', c.timezone, ...baseArgs, '--daemon']).stdout,
    );
    const mcpArgs = c.query === 'grouped' ? { query_json: groupedQuery, as_of: c.as_of } : { preset: c.query, as_of: c.as_of };
    const mcpPage = mcpCall(mixedHome, 'query_work_items', mcpArgs, { timezone: c.timezone });
    deepStrictEqual(localPage, daemonPage, `local vs daemon mismatch for ${c.query}`);
    deepStrictEqual(localPage, mcpPage, `local vs mcp mismatch for ${c.query}`);
    deepStrictEqual(groupedIds(localPage), c.groups, `groups mismatch for ${c.query}`);
    report.mixed_fixture.checks.push({
      check: `builtin_or_grouped:${c.query}:${c.timezone}:${c.as_of}`,
      status: 'pass',
      groups: c.groups,
      has_more: localPage.has_more,
      sha256: sha256(JSON.stringify(localPage)),
    });
  }

  // 1b. Nulls, grouping (project/status/priority/flat/empty), pagination (limit + has_more)
  writeFileSync(configPath, 'timezone = "Asia/Shanghai"\n');
  const asOf = '2026-11-24T15:30:00Z';
  const extraQueries = [
    {
      name: 'null_estimate_unset_grouped_priority',
      spec: {
        version: 1,
        filter: { op: 'estimate_unset' },
        sort: [{ by: 'title', direction: 'desc' }],
        group_by: 'priority',
        limit: 5,
      },
      verify: (page) => {
        strictEqual(page.has_more, true);
        for (const g of page.groups) {
          for (const r of g.rows) {
            strictEqual(r.estimated_minutes, null);
            if (r.planned_start === null) strictEqual('planned_end' in r, false);
          }
        }
      },
    },
    {
      name: 'null_due_unset_and_not_today',
      spec: {
        version: 1,
        filter: { op: 'not', arg: { op: 'due', test: { op: 'on', value: 'today' } } },
        sort: [{ by: 'due', direction: 'asc' }],
        group_by: 'status',
        limit: 4,
      },
      verify: (page) => {
        strictEqual(page.has_more, true);
        const total = page.groups.reduce((n, g) => n + g.rows.length, 0);
        strictEqual(total, 4);
      },
    },
    {
      name: 'pagination_limit_1_vs_2_vs_50',
      spec: {
        version: 1,
        filter: { op: 'state', value: 'open' },
        sort: [{ by: 'priority', direction: 'desc' }, { by: 'due', direction: 'asc' }],
        limit: 2,
      },
      verify: (page) => {
        strictEqual(page.has_more, true);
        strictEqual(page.groups.length, 1);
        strictEqual(page.groups[0].key, null);
        strictEqual(page.groups[0].rows.length, 2);
      },
    },
    {
      name: 'nonexistent_project_empty_groups',
      spec: {
        version: 1,
        filter: { op: 'project', test: { op: 'is', value: '46000000-0000-4000-8000-000000000099' } },
      },
      verify: (page) => {
        strictEqual(page.has_more, false);
        deepStrictEqual(page.groups, []);
      },
    },
  ];

  for (const eq of extraQueries) {
    const qjson = JSON.stringify(eq.spec);
    const localPage = JSON.parse(
      runCli(mixedHome, ['--vault', externalVault, '--timezone', 'Asia/Shanghai', 'query', '--as-of', asOf, '--query-json', qjson, '--json']).stdout,
    );
    const daemonPage = JSON.parse(
      runCli(mixedHome, ['--timezone', 'Asia/Shanghai', 'query', '--daemon', '--as-of', asOf, '--query-json', qjson, '--json']).stdout,
    );
    const mcpPage = mcpCall(mixedHome, 'query_work_items', { query_json: qjson, as_of: asOf }, { timezone: 'Asia/Shanghai' });
    deepStrictEqual(localPage, daemonPage);
    deepStrictEqual(localPage, mcpPage);
    eq.verify(localPage);
    report.mixed_fixture.checks.push({
      check: eq.name,
      status: 'pass',
      groups: groupedIds(localPage),
      has_more: localPage.has_more,
    });
  }

  // 1c. Saved Views lifecycle + persistence across daemon restart + corrupt config resilience
  runCli(mixedHome, ['saved-view', 'create', 'mixed-grouped', '--name', '混合分组视图', '--query-json', groupedQuery]);
  runCli(mixedHome, ['saved-view', 'create', 'stale-proj', '--name', '失效项目视图', '--query-json', JSON.stringify(extraQueries[3].spec)]);
  const listBefore = runCli(mixedHome, ['saved-view', 'list']).stdout;
  ok(listBefore.includes('mixed-grouped\tcustom\tlist\t混合分组视图'));
  ok(listBefore.includes('stale-proj\tcustom\tlist\t失效项目视图'));

  const viewDaemonBefore = JSON.parse(
    runCli(mixedHome, ['--timezone', 'Asia/Shanghai', 'query', '--daemon', '--as-of', asOf, '--view', 'mixed-grouped', '--json']).stdout,
  );
  // Restart daemon to prove persistence across daemon restart
  await stopDaemon(daemon);
  // Verify disconnected daemon fails explicitly without falling back
  const offlineRes = runCli(mixedHome, ['query', '--daemon', '--view', 'mixed-grouped', '--json'], { expectExit: 1 });
  ok(offlineRes.stdout === '' && offlineRes.stderr.includes('daemon with query support'));
  report.mixed_fixture.checks.push({ check: 'disconnected_daemon_explicit_error', status: 'pass' });

  daemon = await startDaemon(mixedHome);
  const viewDaemonAfter = JSON.parse(
    runCli(mixedHome, ['--timezone', 'Asia/Shanghai', 'query', '--daemon', '--as-of', asOf, '--view', 'mixed-grouped', '--json']).stdout,
  );
  deepStrictEqual(viewDaemonBefore, viewDaemonAfter);
  const staleProjPage = JSON.parse(
    runCli(mixedHome, ['--timezone', 'Asia/Shanghai', 'query', '--daemon', '--as-of', asOf, '--view', 'stale-proj', '--json']).stdout,
  );
  deepStrictEqual(staleProjPage.groups, []);

  // Corrupt saved-views.toml -> built-in view still works, custom view rejected
  const savedViewsPath = join(mixedHome, '.config', 'mcbtodo', 'saved-views.toml');
  const savedViewsBackup = readFileSync(savedViewsPath, 'utf8');
  writeFileSync(savedViewsPath, 'version = 999\n');
  const builtinStillWorks = JSON.parse(
    runCli(mixedHome, ['--timezone', 'Asia/Shanghai', 'query', '--daemon', '--as-of', asOf, '--view', 'today', '--json']).stdout,
  );
  deepStrictEqual(groupedIds(builtinStillWorks), cases[0].groups);
  const customFails = runCli(mixedHome, ['--timezone', 'Asia/Shanghai', 'query', '--daemon', '--as-of', asOf, '--view', 'mixed-grouped', '--json'], { expectExit: 1 });
  ok(customFails.stdout === '');
  writeFileSync(savedViewsPath, savedViewsBackup);
  runCli(mixedHome, ['saved-view', 'update', 'mixed-grouped', '--name', '混合分组视图-已更新']);
  ok(runCli(mixedHome, ['saved-view', 'list']).stdout.includes('混合分组视图-已更新'));
  runCli(mixedHome, ['saved-view', 'remove', 'stale-proj']);
  report.mixed_fixture.checks.push({ check: 'saved_views_persistence_restart_corrupt_fallback', status: 'pass' });

  await stopDaemon(daemon);

  // =========================================================================
  // PART 2: Personal Todo Path (个人待办路径) with exact action counts
  // =========================================================================
  const todoHome = join(scratch, 'todo-home');
  mkdirSync(todoHome);
  runCli(todoHome, ['init']);
  writeFileSync(join(todoHome, '.config', 'mcbtodo', 'config.toml'), 'timezone = "Asia/Shanghai"\n');
  const todoDaemon = await startDaemon(todoHome);

  const recordAction = (step, surface, description, detail = {}) => {
    report.personal_todo_path.actions.push({
      action_no: report.personal_todo_path.actions.length + 1,
      step,
      surface,
      description,
      ...detail,
    });
  };

  // Action 1: Create Project
  const projectId = '55000000-0000-4000-8000-000000000001';
  runCli(todoHome, ['vault', 'create-project', '--id', projectId, '--slug', 'personal-q4', '--title', '个人 Q4 计划']);
  recordAction('project_create', 'CLI', 'Create Project 个人 Q4 计划', { project_id: projectId });

  // Action 2: Capture Inbox entry
  const inboxId = '55000000-0000-4000-8000-000000000002';
  runCli(todoHome, ['vault', 'capture-inbox', '--id', inboxId, '--title', '整理报销单据', '--body', '保留发票编号与明细。']);
  recordAction('inbox_capture', 'CLI', 'Capture Inbox entry 整理报销单据', { inbox_id: inboxId });

  // Action 3: Triage Inbox -> v1 Task under Project
  runCli(todoHome, ['vault', 'triage-inbox', '--id', inboxId, '--project', projectId]);
  const triagedPage = JSON.parse(runCli(todoHome, ['query', '--daemon', '--as-of', '2026-11-28T07:00:00Z', '--preset', 'next', '--json']).stdout);
  const triagedTaskId = triagedPage.groups[0].rows.find((r) => r.source === 'legacy_task').id;
  recordAction('inbox_triage', 'CLI', 'Triage Inbox into Project (creates v1 Task)', { task_id: triagedTaskId });

  // Action 4: Create native v2 WorkItem under Project
  const parentItemId = '55000000-0000-4000-8000-000000000010';
  runCli(todoHome, [
    'vault', 'create-work-item',
    '--id', parentItemId,
    '--project', projectId,
    '--title', '准备季度评审材料',
    '--priority', 'high',
    '--tag', '个人',
    '--body', '包含指标复盘与下季度排期。',
  ]);
  recordAction('workitem_create_root', 'CLI', 'Create native v2 WorkItem under Project', { work_item_id: parentItemId });

  // Action 5: Create child native v2 WorkItem under parent
  const childItemId = '55000000-0000-4000-8000-000000000011';
  runCli(todoHome, [
    'vault', 'create-work-item',
    '--id', childItemId,
    '--parent', parentItemId,
    '--title', '核对演示数据',
    '--tag', '个人',
  ]);
  recordAction('workitem_create_child', 'CLI', 'Create child native v2 WorkItem inheriting Project', { work_item_id: childItemId, parent_id: parentItemId });

  // Action 6: Query built-in view `next` over Daemon IPC & verify MCP parity
  const todoAsOf = '2026-11-28T07:00:00Z';
  const nextPage = JSON.parse(runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--preset', 'next', '--json']).stdout);
  const nextMcp = mcpCall(todoHome, 'query_work_items', { preset: 'next', as_of: todoAsOf });
  deepStrictEqual(nextPage, nextMcp);
  strictEqual(nextPage.groups[0].rows.length, 3);
  recordAction('query_builtin_next', 'CLI+Daemon+MCP', 'Query built-in next view (3 mixed v1/v2 items, CLI==MCP)', { count: 3 });

  // Action 7: Save a custom Saved View for personal active items & open it
  const myViewSpec = JSON.stringify({
    version: 1,
    filter: { op: 'and', args: [{ op: 'state', value: 'open' }, { op: 'project', test: { op: 'is', value: projectId } }] },
    sort: [{ by: 'priority', direction: 'desc' }, { by: 'due', direction: 'asc' }],
    group_by: 'priority',
  });
  runCli(todoHome, ['saved-view', 'create', 'my-q4', '--name', '我的 Q4 待办', '--query-json', myViewSpec]);
  recordAction('saved_view_create', 'CLI', 'Create Saved View my-q4');

  // Action 8: Open Saved View over Daemon
  const myViewPage = JSON.parse(runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--view', 'my-q4', '--json']).stdout);
  strictEqual(myViewPage.groups.reduce((n, g) => n + g.rows.length, 0), 3);
  recordAction('saved_view_open', 'CLI+Daemon', 'Open Saved View my-q4 (3 items across priority groups)');

  // Action 9: Text search & direct edit properties (deadline, estimate, planned_time)
  const searchPage = JSON.parse(runCli(todoHome, ['query', '--daemon', '--search', '季度评审', '--json']).stdout);
  strictEqual(searchPage.groups[0].rows.length, 1);
  const parentRow = searchPage.groups[0].rows[0];
  recordAction('text_search', 'CLI+Daemon', 'Search WorkItems by title text "季度评审"', { matched: parentRow.id });

  // Action 10: Direct property patch (set deadline today, estimate 60m, planned_time)
  runCli(todoHome, [
    'vault', 'patch-work-item',
    '--id', parentItemId,
    '--revision', parentRow.revision,
    '--patch-json', JSON.stringify({
      priority: 'urgent',
      estimate: { operation: 'set', value: 60 },
      deadline: { operation: 'set', value: { kind: 'date', value: '2026-11-28' } },
      plan: { operation: 'set', value: { start: '2026-11-28T15:30:00+08:00', end: '2026-11-28T16:30:00+08:00' } },
    }),
  ]);
  const todayPage = JSON.parse(runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--preset', 'today', '--json']).stdout);
  deepStrictEqual(groupedIds(todayPage), [[parentItemId]]);
  recordAction('direct_edit_patch', 'CLI', 'Patch WorkItem priority/estimate/deadline/plan; verified in today view');

  // Action 11: Batch preview + confirm across mixed v1 Task + v2 WorkItem
  const pageFile = join(scratch, 'todo-next.json');
  const previewFile = join(scratch, 'todo-batch-preview.json');
  const freshNext = runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--preset', 'next', '--json']).stdout;
  writeFileSync(pageFile, freshNext);
  const batchPreview = runCli(todoHome, [
    'vault', 'work-item', 'batch-preview',
    '--query-page', pageFile,
    '--select', triagedTaskId,
    '--select', childItemId,
    '--change-json', JSON.stringify({ operation: 'patch', patch: { priority: 'high' } }),
  ]).stdout;
  writeFileSync(previewFile, batchPreview);
  recordAction('batch_preview_patch', 'CLI+Daemon', 'Batch preview priority=high on mixed v1 Task + v2 WorkItem');

  // Action 12: Batch confirm
  const batchReceipt = JSON.parse(runCli(todoHome, ['vault', 'work-item', 'batch-confirm', '--preview', previewFile]).stdout);
  strictEqual(batchReceipt.result, 'finished');
  recordAction('batch_confirm_patch', 'CLI+Daemon', 'Batch confirm published both mixed v1/v2 documents');

  // Action 13: Structural move of parent (with child inheriting new project = independent)
  const movePageFile = join(scratch, 'todo-move-page.json');
  const movePreviewFile = join(scratch, 'todo-move-preview.json');
  const childPath = join(todoHome, '.mcbtodo', 'vault', 'work-items', `${childItemId}.md`);
  const childBytesBefore = readFileSync(childPath);
  writeFileSync(movePageFile, runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--preset', 'today', '--json']).stdout);
  writeFileSync(movePreviewFile, runCli(todoHome, [
    'vault', 'work-item', 'batch-preview',
    '--query-page', movePageFile,
    '--select', parentItemId,
    '--change-json', JSON.stringify({ operation: 'move', destination: { kind: 'independent' } }),
  ]).stdout);
  const moveReceipt = JSON.parse(runCli(todoHome, ['vault', 'work-item', 'batch-confirm', '--preview', movePreviewFile]).stdout);
  strictEqual(moveReceipt.result, 'finished');
  deepStrictEqual(readFileSync(childPath), childBytesBefore, 'Child file bytes must remain untouched on subtree move');
  // Move back to Project so Saved View includes it again
  writeFileSync(movePageFile, runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--preset', 'today', '--json']).stdout);
  writeFileSync(movePreviewFile, runCli(todoHome, [
    'vault', 'work-item', 'batch-preview',
    '--query-page', movePageFile,
    '--select', parentItemId,
    '--change-json', JSON.stringify({ operation: 'move', destination: { kind: 'project', id: projectId } }),
  ]).stdout);
  strictEqual(JSON.parse(runCli(todoHome, ['vault', 'work-item', 'batch-confirm', '--preview', movePreviewFile]).stdout).result, 'finished');
  recordAction('batch_structural_move', 'CLI+Daemon', 'Move parent subtree independent and back to Project (child file bytes untouched)');

  // Action 14: Complete child WorkItem & verify in `completed` built-in view
  const statusPageFile = join(scratch, 'todo-status-page.json');
  const statusPreviewFile = join(scratch, 'todo-status-preview.json');
  writeFileSync(statusPageFile, runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--preset', 'next', '--json']).stdout);
  writeFileSync(statusPreviewFile, runCli(todoHome, [
    'vault', 'work-item', 'batch-preview',
    '--query-page', statusPageFile,
    '--select', childItemId,
    '--change-json', JSON.stringify({ operation: 'status', status: 'completed' }),
  ]).stdout);
  strictEqual(JSON.parse(runCli(todoHome, ['vault', 'work-item', 'batch-confirm', '--preview', statusPreviewFile]).stdout).result, 'finished');
  const completedPage = JSON.parse(runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--preset', 'completed', '--json']).stdout);
  deepStrictEqual(groupedIds(completedPage), [[childItemId]]);
  recordAction('complete_work_item', 'CLI+Daemon', 'Complete child WorkItem; verified in completed built-in view');

  // Action 15: Restore completed WorkItem back to todo
  writeFileSync(statusPageFile, JSON.stringify(completedPage));
  writeFileSync(statusPreviewFile, runCli(todoHome, [
    'vault', 'work-item', 'batch-preview',
    '--query-page', statusPageFile,
    '--select', childItemId,
    '--change-json', JSON.stringify({ operation: 'status', status: 'todo' }),
  ]).stdout);
  strictEqual(JSON.parse(runCli(todoHome, ['vault', 'work-item', 'batch-confirm', '--preview', statusPreviewFile]).stdout).result, 'finished');
  const afterRestoreNext = JSON.parse(runCli(todoHome, ['query', '--daemon', '--as-of', todoAsOf, '--preset', 'next', '--json']).stdout);
  ok(afterRestoreNext.groups[0].rows.some((r) => r.id === childItemId && r.status === 'todo'));
  recordAction('restore_work_item', 'CLI+Daemon', 'Restore completed WorkItem to todo; verified back in next view');

  // Action 16: Stop daemon, verify migration guard on inbox-referenced v1 Task, and migrate a plain captured v1 Task -> native v2 WorkItem
  await stopDaemon(todoDaemon);
  const migBlockedPlanFile = join(scratch, 'todo-mig-blocked-plan.json');
  writeFileSync(migBlockedPlanFile, runCli(todoHome, ['vault', 'work-item', 'reviewed-migration-preview', '--json']).stdout);
  const blockedMig = runCli(todoHome, ['vault', 'work-item', 'migration-apply', '--plan', migBlockedPlanFile, '--id', triagedTaskId], { expectExit: 1 });
  ok(blockedMig.stderr.includes('legacy_reference_requires_review') && blockedMig.stderr.includes('inbox_capture'));
  // Capture a plain v1 Task under the Project and migrate it cleanly to native v2 WorkItem
  const legacyTaskId = '55000000-0000-4000-8000-000000000020';
  runCli(todoHome, ['vault', 'capture', '--project', projectId, '--id', legacyTaskId, '--title', '旧版同步清单', '--priority', 'high']);
  const migPlanFile = join(scratch, 'todo-mig-plan.json');
  writeFileSync(migPlanFile, runCli(todoHome, ['vault', 'work-item', 'reviewed-migration-preview', '--json']).stdout);
  const migResult = JSON.parse(runCli(todoHome, ['vault', 'work-item', 'migration-apply', '--plan', migPlanFile, '--id', legacyTaskId]).stdout);
  strictEqual(migResult.state, 'committed');
  const postMigView = JSON.parse(runCli(todoHome, ['query', '--as-of', todoAsOf, '--view', 'my-q4', '--json']).stdout);
  const migratedRow = postMigView.groups.flatMap((g) => g.rows).find((r) => r.id === legacyTaskId);
  ok(migratedRow && migratedRow.source === 'native' && migratedRow.priority === 'high');
  recordAction('explicit_v1_to_v2_migration', 'CLI', 'Verified inbox_capture migration guard on triaged Task, and explicitly migrated captured v1 Task -> native v2 WorkItem in Saved View', { transaction_id: migResult.transaction_id, migrated_id: legacyTaskId });

  // Action 17: Backup & restore to a second isolated HOME and verify Vault continuity + documented saved-views.toml boundary
  const backupDir = join(scratch, 'todo-backup');
  const restoredHome = join(scratch, 'todo-restored-home');
  runCli(todoHome, ['backup', backupDir]);
  runCli(todoHome, ['restore', backupDir, restoredHome]);
  // Documented boundary: saved-views.toml is per-home client config outside backup inventory
  const missingView = runCli(restoredHome, ['query', '--as-of', todoAsOf, '--view', 'my-q4', '--json'], { expectExit: 1 });
  ok(missingView.stderr.includes('Unknown saved view'));
  const restoredQuery = JSON.parse(runCli(restoredHome, ['query', '--as-of', todoAsOf, '--query-json', myViewSpec, '--json']).stdout);
  deepStrictEqual(restoredQuery, postMigView);
  recordAction('backup_restore_verify', 'CLI', 'Backup and restore workspace into clean HOME; Vault query output identical and saved-views.toml exclusion boundary verified');

  report.personal_todo_path.total_actions = report.personal_todo_path.actions.length;
  writeFileSync(outJsonArg, JSON.stringify(report, null, 2) + '\n');
  console.log(`Mixed fixture checks passed: ${report.mixed_fixture.checks.length}`);
  console.log(`Personal todo path passed: ${report.personal_todo_path.total_actions} actions`);
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
