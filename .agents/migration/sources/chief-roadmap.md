> 项目来源记录。私有包 `originals/chief-roadmap.md` 的原始 SHA-256 为 `3dd499190d1751be65ce82128f72a9b0a3a4f77ff3e96cd8a07253d898c7f3ea`。公开版省略个人路径、主机标识和 URL 跟踪参数。

# mcbtodo architecture acceptance

2026-11-24. The owner roadmap is the Orca attachment `originals/roadmap.txt`. The local Run is `run_dcc381bd56bd`, 项目 `mcbtodo`. Main and the Phase 0 source baseline were checked at `a429008d03c11e425aaf3b9b6039a5a93baa5244`. Candidate SHAs below identify isolated work.

## Evidence and dependencies

| Area | Accepted evidence | Open gate |
| --- | --- | --- |
| Phase 0 | Items 3, 4, 11 and 12 cover the baseline CLI, real MCP, smoke, backup/restore, one captured historical workflow branch, release whole-process latency, and a Vault journey through CLI, MCP stdio, PTY and restore. Docs `storage-and-sync.md` and `architecture-assessment.md` record the pre-refactor contracts. | Carry item 12 `1007944`, a child of `cf7c89c`, into the Phase 1 combined candidate. |
| Phase 1 | Item 2 Outline systemd candidate `8a62fe1`. Item 6 standalone capture `8f068ae`. Item 10 proposal availability and Applying eligibility candidate `dde208b`, a direct descendant of item 7 `533188d`. | Item 8 integrates Outline and standalone capture. Then recursion, lifecycle, metadata, migration preview and combined acceptance. |
| Phase 2 | Item 9 shared query design. Item 11 fixture and process benchmarks available for reuse. | Shared query, Saved Views, editing and search, bulk changes and moves, integrated acceptance at `task_123a95843553`. |
| Phase 3 | Item 14 drafts the Command Registry compatibility slice. Item 15 establishes pre-refactor input and rendering measurements. | `task_28ca6a35bf3d` follows Phase 2 and the command design. Then `task_fe323b757c1a` covers the modal keymap, `task_85e5c22730af` covers workspaces, and `task_72d5997d47fa` covers combined acceptance. |
| Phases 4–8 | Existing calendar, timer, worker, journal and proposal behavior is covered in Phase 0 evidence. | Validate redesigned time, workflow, events, resources, context, agent and platform behavior against the roadmap. |

## Phase 0 performance

Item 11 holds replay scripts and 146 raw samples. On Linux AArch64, the 33,465 Markdown files included 10,000 legacy Task, 22,500 WorkUnit, 125 Project and 840 CalendarEvent records. Warm release `validate` median/P95 was 567.95/630.16 ms. Warm release Outline was 641.86/739.13 ms. With the Vault file data pages evicted for every sample the figures were 722.25/749.52 ms and 794.01/831.76 ms. These timings cover full CLI invocations. The process retained metadata and device cache effects in the eviction condition. Reports are attached to item 11.

## Final audit

Use one stable candidate and pin the evidence to its SHA. Check preservation of IDs, references and execution evidence through migration and backups. Keep the five user journeys from §18 visible through their owning phases: personal task, research project, daily planning, research workflow and code project. Verify at least 10,000 WorkItems, common hot index queries and local input at 50 ms P95, normal rendering against 16.7 ms, typed workflow collections and records, practical node coverage, restart behavior for Wait/Approval/Attempt, and fail-closed behavior. Record actual platform coverage and any deviations.

## 2026-11-28 integration follow-up

- #54 is on dispatch `ctx_eaaf1f5b386f` for `task_c5433c465e59`. The active draft cleared selection when installing a new filtered result. Clarification `msg_9706729d0e9e` requests actual cross-filter selection and bids for revision checks, including an externally modified hidden target, in both PTY modes. Check the final evidence before starting `task_123a95843553`.
- 私有报告 `mcbtodo-phase2-joint-prep/REPORT.md` pins the parameterized native migration replay and the dynamic 110×52 → 28×6 → 110×52 PTY proof in both calendar modes. Rerun the former on the Phase 2 joint SHA and the latter on the Phase 3 joint SHA.
- The Phase 7 candidate must also include #44 (`task_dbcd4a29a945`) for native WorkItem Workflow Binding and artifact Evidence. Check ancestry or integrate the #44 candidate before Phase 7 acceptance. The current DAG does not directly enforce that dependency.
- Phase 2 closed on `d86fb86530df2a21c259f31b3e8ff4241cf05d67`. Phase 3 Proposal Registry closed on code `90d14f6ffa1af8dd60c6e055ae9dfa473dfdbabd` with evidence `b443fb7c57bba84f43102fc2653f03488eef0730`. Integrated Phase 3 preparation is in 私有报告 `mcbtodo-phase3-acceptance/REPORT.md`.
- §18 Case 1 completion history passed on `413f2f35804ede33fa3965566e23116a57858fbd`. `task_72d5997d47fa` must explicitly integrate it. `evidence/case1-modal-replay/REPORT.md` records the merge preflight, validated command baseline, single-key negative control, and the default/custom single-key acceptance commands.
