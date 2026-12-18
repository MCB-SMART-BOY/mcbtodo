# mcbtodo 0.2.2

This patch releases Vault read locks at the end of each read even when a concurrent child process inherits the file descriptor. A follow-up edit or migration recovery can immediately acquire the writer lock. Other active readers and writers still block conflicting access.

The TUI latency check now intercepts the combined Views request during outline refresh. Large CLI branches continue to load on demand to stay within the default Windows stack size.

Use the same version of the CLI, Daemon and worker. Stop the Daemon and back up the workspace before upgrading. This release changes IPC, workflow and journal storage. Test recovery on a copy before using older data. Pause external editors and sync during migration and recovery.

- Both `mcb` and `mcbtodo` expose the daily workbench. Capture, plan, reschedule, inspect blockers, complete work, see newly ready tasks and undo changes.
- Agents can draft changes over MCP. Review the exact differences, select a subset and apply or withdraw a plan. External edits invalidate stale approvals.
- Native WorkItems can coexist with Task and WorkUnit documents. Use `vault work-item migration-preview` and `migration-rehearsal` for whole-Vault checks. Use `reviewed-migration-preview` for a plan accepted by `migration-apply`. Projection v1 rejects records it cannot represent.
- Use `mcb schedule` for one item and `mcb availability` for working hours, free windows and independent time blocks. The TUI includes asynchronous calendar loading and shared plan review.
- The workflow runtime adds scheduling, recovery, effect receipts, worker supervision and approval handling. The graph service now uses the published Meros 0.3 runtime.

The Linux archives include four commands, the user service and the license. The desktop preview is available as a separate source workspace under `gui/`. It is excluded from the CLI package and crates.io release. Use the full repository checkout for GUI development and the complete fixtures.

Builds follow stable Rust. The 17 publishable workspace crates use version 0.2.2.
