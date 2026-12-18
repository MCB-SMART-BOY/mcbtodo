# Mixed WorkItem query fixture

The 17 synthetic Markdown documents exercise Phase 1 loading and the first
shared query slice. `cases.json` records ordered UUID groups independently of
the executor. `grouped.json` supplies the custom query. Run the application
integration tests or `cargo xtask smoke-work-query`. The smoke copies the Vault
into a temporary external Vault and a temporary default Vault before launching
CLI, Daemon, MCP and PTY clients.

UUID suffixes `01`–`0c` correspond to A–L. A and I tie on title, priority, and
calendar deadline. B depends on cancelled E. C is a v1 review item. D is done
and F is archived. G has a native planned start, H reaches its timed deadline
exactly at the reference clock, and L crosses Shanghai midnight before it
crosses UTC midnight. Deep leaf K inherits its Project through a chain rooted
in legacy A. I is unassigned. A and K share the exact tag `研究`.

The frozen reference is November 24, 2026 at 15:30 UTC in Asia/Shanghai.
Next yields J, H, A, I, L, K. J precedes H due to its earlier day, A and I
break their tie by UUID, and undated K sorts last. Further cases test scheduling
at exact start, strict overdue comparison, the timezone change, local midnight,
and grouping after the global limit. The application tests generate a second
throwaway Vault for the New York DST fold and oversized-page rejection.
