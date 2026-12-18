# Documentation Index

Use this index to find the document that owns a command, component boundary,
design goal, or acceptance result. Resolve discrepancies against the
implementation and its tests, then update the affected documents together.

## Start Here

- [Release 0.2.0](release-0.2.md) covers the commands, migration choices and upgrade precautions.

- [Plan a day together](day-plans.md) covers the shared workbench, MCP drafts, human selection, approval, batch undo and recovery.

- [Resume work the next day](resume.md) covers rollover, rescheduling, dependencies, reopening and guarded undo.
- [Daily MCP tools](mcp-daily.md) covers agent setup, permissions, preview and verification.
- [Daily work from an empty Vault](daily-loop.md) covers new work, inbox, deadlines, block moves, conflict review and unlocks.
- [Workbench and collaboration review](workspace-decisions.md) distinguishes selection, scope, delegation, scheduling and completion.
- [Blueprint review](blueprint-review.md) compares launch goals, implemented features and missing daily workflows.
- [Complete a batch](done-batch.md) covers stdin, event order, recovery and Btrfs measurements.
- [TUI daily work and dependencies](tui-daily.md) covers keyboard focus and terminal sizes.
- [Desktop workbench](gui-daily.md) covers the separate Linux GUI build and window checks.

- [User guide and command reference](../README.md): supported commands,
  configuration locations, operating-system scope, and release status.
- [Contribution guide](../CONTRIBUTING.md): change scope, testing, and
  third-party material handling.
- [Architecture](architecture.md): crate ownership, CLI/TUI/MCP routes,
  Daemon and Worker responsibilities, and platform capability gates.
- [Design](design.md): product goals and acceptance requirements. Goals are
  not implementation claims.
- [WorkItem query contract](workitem-query.md): V1 syntax, clock, row order,
  bounds, and follow-on slices.
- [Architecture acceptance assessment](architecture-assessment.md): source
  audit, dated CI and smoke evidence, and outstanding acceptance gaps.
- [Phase 3 Proposal command registry acceptance](../evidence/phase3-command-registry/report.md)
  records the Phase 2 source audit, PTY checks, and compatibility results.
- [Phase 3 Modal Keymap and Command Hints acceptance](../evidence/phase3-modal-keymap/report.md)
  records the expanded Command Registry, modal keymap, dynamic help, Command
  Palette, legacy compatibility, and repeatable PTY verification.
- [Phase 3 pane workspace acceptance](../evidence/phase3-pane-workspace/report.md)
  records the keyboard paths and repeatable Tasks and Projects PTY checks.
- [Phase 3 joint TUI acceptance](../evidence/phase3-joint-acceptance/report.md)
  records the release candidate, end-to-end PTY journey, large-Vault timings,
  and Linux workspace, sandbox, and systemd results.
- [Native WorkItem performance fixture](../benchmarks/native-workitems/README.md):
  deterministic §18 dataset, release read verification, and PTY input selectors.
- [§18 Case 2 research-project acceptance](../evidence/research-project-case2/report.md):
  offline replay, baseline CLI evidence, and joint-candidate assertions.
- [Proposal Application acceptance](../evidence/proposal-application/REPORT.md):
  fixed candidate, raw logs, and reproduction for queue compatibility, PTY
  decisions, and cross-home recovery.
- [Workflow Application acceptance record](../evidence/workflow-application/REPORT.md):
  fixed revisions, executable checks, entry-point coverage, and the Proposal
  follow-up.
- [Naming and publication](naming.md): Cargo package names, binaries, and
  crates.io readiness.
- [License and third-party material](licensing.md): the project's
  Apache-2.0 license and review requirements for externally sourced material.
- [Third-party notices](third-party-notices.md): Meros dependency attribution,
  license option, and upstream notice status for the graph adapter.
- [Apache License 2.0](../LICENSE): project license text.
- [Agent adapter protocol](agent-adapter.md): local adapter authorization,
  Unix socket and stdio plugin contracts, and Codex configuration.
- [TUI design system](tui-design.md): presentation boundaries, theme,
  responsive layout, and visual tests.
- [Storage and sync model](storage-and-sync.md): data authority,
  transaction and recovery rules, private backup, and manual completion-event
  exchange.
- [Read-only projection snapshot contract v1](contracts/mcbtodo-projection-v1.md):
  versioned read-only Vault snapshot format, entity/relation mapping, schemas,
  examples, and consistency vectors used by independent consumers.
- [Vault change capture](vault-capture.md) compares write policies, directory evidence, dropped events, process restarts and publication timings.
- [Restart recovery and daily queries](recovery-daily.md) covers cache trust, CLI behavior, timings and reproducible experiments.
- [Completion and batch queries](complete-pipelines.md) covers receipts, versioned input, wide graphs, process pipelines and repeatable measurements.
- [Daily CLI design review](cli-review.md) tracks the implemented reads and completion alongside future editing commands and stable numbers.
- [Daemon submissions and measurements](daemon-submission.md) covers shared queries, local write preflight, fallback and socket workloads.
- [Meros Runtime](meros-runtime.md) covers the local facade, submission, commit receipts, failure handling and performance measurements.
- [Meros integration](meros-integration.md): production WorkUnit graph
  integration architecture, feature switch/fallback, identity and authority
  boundaries, lifecycle evidence, and historical Stage 3 assessment.
- [Focus reports](focus-reports.md): timer report semantics and output formats.
- [Phase 4 scheduling product evidence](../evidence/phase4-scheduling-product/report.md)
  records the CLI replay and the Product/Runtime integration steps.
- [Systemd deployment](../deploy/systemd/README.md): Linux user-service
  installation and diagnostics.
- [Distribution](../distro/README.md): tagged source archives, crates.io
  publication order, and Linux distribution package locations.
- [Dependency maintenance](dependency-maintenance.md): Dependabot cadence and
  review expectations for Cargo and GitHub Actions updates.
- [Runnable examples](../examples/README.md): release checks in a Vault and
  the page-table check workflow.
- [Case 4 offline research workflow fixture](../tests/fixtures/workflow-case4/README.md)
  covers the synthetic square-series experiment and joint-candidate replay.
- [Documentation workflow](../.agents/workflows/documentation.md):
  documentation ownership, evidence, and synchronization rules.
- [Architecture workflow](../.agents/workflows/architecture.md): scenario-led
  boundary changes, dependency direction, and architecture verification.

## AI Workflows

The canonical workflow registry is
[`../.agents/registry.toml`](../.agents/registry.toml). Its registered
procedures are:

- [`develop`](../.agents/workflows/develop.md): implementation boundaries,
  focused testing, and delivery checks.
- [`contribution`](../.agents/workflows/contribution.md): review of
  externally sourced material and acceptance boundaries.
- [`review`](../.agents/workflows/review.md): risk-first review, invariants, and
  findings.
- [`release`](../.agents/workflows/release.md): third-party license review,
  package validation, and explicit publication gates.
- [`documentation`](../.agents/workflows/documentation.md): evidence,
  consistency, indexing, and documentation verification.
- [`architecture`](../.agents/workflows/architecture.md): scenario-led
  architecture changes and boundary evidence.
- [`architecture-evolution`](../.agents/workflows/architecture-evolution.md):
  staged architecture evolution, invariants, and acceptance gates.
- [`audit`](../.agents/workflows/audit.md): repository audit, evidence
  classification, gap analysis, and scoped implementation slices.
- [`ports`](../.agents/workflows/ports.md): stable business ports, adapter
  contracts, and boundary verification.
- [`storage`](../.agents/workflows/storage.md): business repositories, SQLite
  transactions, migrations, snapshots, and recovery.
- [`agent`](../.agents/workflows/agent.md): Agent providers, policy, transport,
  sessions, supervision, and Codex integration.
- [`platform`](../.agents/workflows/platform.md): platform capability states,
  optional tools, and fail-closed sandbox behavior.
- [`tui`](../.agents/workflows/tui.md): ScreenModel, theme, layout, keymaps,
  terminal fallback, and visual tests.
- [`sync`](../.agents/workflows/sync.md): backup, event identity, restore
  validation, and cross-device sync boundaries.
- [`completion`](../.agents/workflows/completion.md): delivery gates, evidence
  labels, and the A–G completion report.

Harness-specific setup is indexed in
[`../.agents/README.md`](../.agents/README.md); the harness documents and
workflow sources are loaded according to the registry. Update the registry
when adding or removing a workflow, and keep this index synchronized.

## GitHub Actions

These executable CI workflows are separate from the AI workflow registry:

- [Security policy](../SECURITY.md): supported versions and the current
  private vulnerability reporting status.
- [Bug report form](../.github/ISSUE_TEMPLATE/bug_report.yml): structured
  public reports for reproducible non-security defects.
- [Code owners](../.github/CODEOWNERS): review requests for repository
  control-plane files. Required approval still depends on GitHub branch rules.
- [CI](../.github/workflows/ci.yml) runs on push, pull request and manual
  dispatch. The jobs cover both Linux release architectures, native macOS
  and Windows foreground behavior, and separate cross-target Rust checks.
  Linux jobs test the extracted binary archives. Dated results are recorded
  in the assessment.
- [Release preparation](../.github/workflows/release-preparation.yml):
  version-tag push or manual dispatch; validates packages and staged Linux
  binaries and checks that publishable crate archives carry the Apache
  license text, but does not publish crates or create a GitHub Release. Its
  `cargo publish --dry-run --no-verify` step exercises packaging and the
  upload path; the preceding workspace check compiles and tests local
  sources. It does not compile extracted crates against registry-only
  dependencies. Initial publication and isolated verification must follow
  dependency order. A manual dispatch
  validates the selected ref and does not itself assert that the ref is an
  authorized release tag.

## Source of Truth

Use the implementation and its tests to establish what the software
currently does. The user guide owns commands and configuration behavior.
Architecture owns component boundaries and runtime paths. Storage and sync
owns persistence, recovery and exchange behavior. Design owns product
intent and constraints. The assessment owns dated verification evidence.
Agent workflow behavior is defined by `.agents/registry.toml` and its
referenced files.

## Change Documentation Together

For a user-visible behavior change, update the README and the owning detailed
document. For a crate or runtime boundary change, update `architecture.md`.
For a persistence or recovery change, update `storage-and-sync.md`. Record
any new acceptance evidence in `architecture-assessment.md`. For a product
goal or acceptance change, update `design.md` without presenting the goal as
implemented. For release, naming, or licensing changes, update `naming.md`,
`licensing.md`, the `.agents/workflows/release.md` workflow, Cargo
metadata, and the GitHub Actions release-preparation workflow as applicable.

The project-wide engineering rules are in
[`../.agents/instructions.md`](../.agents/instructions.md). Harness setup and
AI workflows are documented in [`../.agents/README.md`](../.agents/README.md).
The `codex`, `claude`, `opencode`, `pi`, and `generic` harness-specific
guides are linked from that registry index and loaded only for the selected
harness.
Use the documentation workflow when changing docs or workflow policy, and
update this index when adding or removing project documentation.

The documentation set includes user and engineering guides, agent harness and
workflow instructions, deployment docs, and executable example guides.
Example Vault Markdown is user-data-shaped fixture content, not project policy
documentation; change it only when the fixture itself needs to change.
- [Vault coverage and WorkItem migration](vault-standard.md) covers the v2
  mapping, offline state audit, scratch switch, rollback and remaining limits.
- [Vault planning batches](vault-plans.md) covers publication, recovery,
  structural updates, stage measurements and distributed execution boundaries.
- [Shared Vault views](vault-views.md) covers in-process publication, Linux
  path capture, IPC recovery and four measured read and response strategies.
- [Vault stage measurements](vault-stages.md) compares snapshots and typed
  changes for application writes, external edits, watch refreshes and queries.
- [Theory and engineering standards](standards/README.md) records the RBIC
  model, the MAS architecture, draft status and open decisions.
- [Design sources](references/README.md) explains the scope and provenance
  of the Greenfield architecture draft.
