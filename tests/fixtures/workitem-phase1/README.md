# Phase 1 WorkItem migration compatibility fixture

Item 31 starts at `733570aa4d7c7e2087481aa4b65113b5e5aa36a0`. The
fixture extends the repository's synthetic Vault and reuses the published
Workflow sample from item 3. `vault/` is the input before Workflow completion.
`prepare` copies it into a new temporary HOME, publishes and binds the stored
Workflow, resumes it through approval, completes the mapping WorkUnit with
Evidence and submits a pending deadline proposal. It stops its daemon before
returning. The generated Vault contains 5 v1 Tasks, 4 v1 WorkUnits and
9 v2 WorkItems, in addition to its Project and calendar documents.

## Baseline

Run these commands from the repository root on Linux with Bun supporting
`Bun.YAML.parse`.

```sh
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
bun tests/fixtures/workitem-phase1/check.mjs baseline target/debug
```

`baseline` owns a disposable workspace, HOME, Vault, service socket and service
process. Its transcript includes the CLI arguments, MCP requests and responses,
exit codes, tree digests, and backup/restore evidence. The source documents,
per-UUID expectations and observations are in [vault/](vault/),
[manifest.json](manifest.json) and [projection.json](projection.json).

| Case | Observed or expected behavior |
| --- | --- |
| Core v1 → v2 mapping | `normal_case.core_apply_slice` selects the translation WorkUnit. Preserve its UUID, Markdown, status, priority, tags, completed prerequisite and effective Project. Convert `parent_task_id` to `parent_id` and use `work-items/<uuid>.md`. |
| Native hierarchy and readiness | A Project root has five descendant levels, a second root has no Project, and a native child points to a v1 Task. The legacy translation unit and a native child both move from blocked to ready when their legacy prerequisite completes. |
| Estimate, deadline and plan | The planning Task/WorkUnit pair carries a date-span activity period, date deadlines, a 45-minute estimate and a scheduled 45-minute time block with a timezone and offsets. `planning_apply_slice` is conditional on the candidate's verified field support. The fixed v2 schema stores the core fields only. |
| Recurrence | The normal Vault has a weekly template and two dated occurrences with fixed UUIDs and `template_id` references. Preserve those v1 documents byte for byte when excluded from the migration selection. A candidate that offers conversion must represent the full recurrence and occurrence fields, or report the blocker. |
| Workflow and history | The completed mapping WorkUnit links to the published revision and successful run step 5. Verify exact revision and artifact bytes, all six traces, full completion event including ID, device ID, timestamp and original observed revision, and pending proposal including its target and expected revision. Keep that WorkUnit outside the positive selections so the proposal still points to the same source revision. |
| Occupied target path | The destination Markdown already exists and carries a different UUID. Baseline `validate` exits `0`. Preview must identify the occupied destination. |
| Unmappable recurrence | A separate valid recurring v1 Task has fields the fixed v2 schema cannot represent. Baseline `validate` exits `0`. Preview must expose any lossless-mapping blocker under the candidate's supported schema. |
| Missing prerequisite | Baseline `validate` exits `1` and identifies the missing prerequisite UUID. |

### MCP stdio

The fixed-start runner sends JSON-RPC to `mcbtodo --timezone Asia/Shanghai mcp
serve`. The transcript includes the protocol metadata and the exact request
and response for each call. [Baseline transcript](evidence/baseline.log)

| Read | Expected result at the fixed start |
| --- | --- |
| `tools/list` | No native `list_work_items` or `get_work_item`. |
| `list_projects` with `{}` | The v1 Project with its hash and title. |
| `list_tasks` with `project_id` | Five v1 Tasks, including the recurring template and both occurrences. No v2 rows. |
| `list_work_units` with `project_id` and the memory `task_id` | The three v1 WorkUnits under memory. The mapping WorkUnit includes its current revision and 120-minute estimate. |
| `list_work_units` with a native root as `task_id` | An empty legacy WorkUnit list. |
| `list_inbox` with `{}` | An empty Inbox. |
| `calendar_day` for `2026-11-20` | Same entries as CLI Calendar, including Project and Task active periods and two v1 time blocks. |

The batch exits `0` and preserves the Vault and service state inventories.
The CLI `vault list-work-items --all-schemas` supplies the mixed projection.

## Reuse for preview and explicit migration

Build the baseline and candidate binaries separately. Create the test HOME with
the baseline binary, then run candidate commands with that HOME. Write all
transcripts and snapshots outside the Vault.

```sh
fixture="$PWD/tests/fixtures/workitem-phase1"
baseline_bin="$PWD/target/debug"  # built from 733570aa… or this fixture commit
candidate_bin=/absolute/path/to/candidate/target/debug
run_dir=$(mktemp -d /tmp/workitem-phase1.XXXXXX)
fixture_home="$run_dir/home"
vault="$fixture_home/.mcbtodo/vault"

bun "$fixture/check.mjs" prepare "$baseline_bin" "$fixture_home"
```

For preview task `task_8e23fd9791e7`, take `tree` inventories before and after each
preview and use `diff -u` to require equality. The command inventories every
relative path, including dotfiles and empty directories, with SHA-256 for
regular files and target paths for symbolic links.

```sh
bun "$fixture/check.mjs" tree "$vault" > "$run_dir/preview.before.json"
# Run the candidate's preview twice against "$vault" and save both outputs.
# Use env HOME="$fixture_home" USERPROFILE="$fixture_home" for candidate CLI.
bun "$fixture/check.mjs" tree "$vault" > "$run_dir/preview.after.json"
diff -u "$run_dir/preview.before.json" "$run_dir/preview.after.json"
```

Require the two preview outputs to agree and check source schema, UUID, path,
revision, proposed target, field mapping and references against the fixture.
Repeat the tree comparison for the two valid conflict Vaults in `conflicts/`
after copying them to separate temporary locations. The missing-reference
Vault exercises validation before migration.

For `task_5a4679428e07`, take a snapshot before the explicit command and after
its run in the same HOME. Start with the core UUID below. Run the planning pair
together once the candidate supports the indicated fields. If item 29 names a
persisted field differently, extend the comparator with the verified equivalent
representation for that field.

```sh
bun "$fixture/check.mjs" capture "$baseline_bin" "$fixture_home" > "$run_dir/before.json"
# Run the candidate's explicit migration for the selected UUID with the fixture HOME.
bun "$fixture/check.mjs" capture "$candidate_bin" "$fixture_home" > "$run_dir/after.json"
bun "$fixture/check.mjs" compare "$run_dir/before.json" "$run_dir/after.json" \
  30000000-0000-4000-8000-000000000003
```

`compare` checks the complete UUID set and compares the canonical CLI result
by UUID, including status, depth, effective Project, parent and readiness.
Selected documents must become v2 at their proposed paths with preserved
Markdown and front matter. Unselected documents, Project and calendar bytes,
the projected calendar entries and the full historical records must agree.
Use a fresh prepared HOME for each attempt. For rejection cases pass no UUIDs
to `compare` and require the full Vault tree to agree as well.

## Item 3 historical runner

The fixed start predates `cargo xtask smoke-workflow-history`. The independently
passed run uses the command and inputs at
`cf7c89cf11ed30da95a7db3260cf841f3da0489b`. Run it from a checkout or archive of
that revision. [Historical fixture provenance and commands](history/README.md)

For a combined candidate with item 3 integrated, use its command and build the
old binaries from `a429008d03c11e425aaf3b9b6039a5a93baa5244` separately. The old
daemon writes the durable prefix and the combined candidate resumes it.

```sh
# Run in the combined candidate.
cargo build --locked -p mcbtodo -p mcbtodo-daemon -p mcbtodo-worker
cargo xtask smoke-workflow-history --bin-dir target/debug \
  --baseline-bin-dir /absolute/path/to/a429008/target/debug
```

## Recorded results

On November 25, 2026, the fixed-start build, `cargo xtask check`, example
validation and mixed baseline exited `0`. Both independent historical runs
exited `0`, including the upgrade from `a429008…` to `cf7c89c…`. A manual
conversion of the core WorkUnit in a temporary Vault passed `compare`
with exit `0`. Removing the prerequisite from the captured comparison data
triggered the expected assertion and exit `1`. The migration commands and
the planning-pair conversion are acceptance runs for the later candidates.
[Mixed baseline transcript](evidence/baseline.log) · [Additional command evidence](evidence/checks.txt)
