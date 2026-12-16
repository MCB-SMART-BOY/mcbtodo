# Third-Party Notices

This file records third-party material used by the workspace where attribution
or license handling needs to be visible outside Cargo metadata. The project's
own code and documentation remain under Apache-2.0 as stated in the root
[`LICENSE`](../LICENSE); this record does not modify that license.

## Meros (production WorkUnit graph adapter behind feature)

`mcbtodo-meros-adapter` (`crates/meros-adapter`) is the only workspace package
with a direct Meros dependency. The application crate depends on it behind the
optional `meros-graph` feature, and the `mcbtodo` and `mcbtodo-daemon` binaries
enable that feature by default so Daemon WorkUnit graph queries use the
production Meros path. Disable it with `--no-default-features` on those crates.
Worker, Vault, domain, workflow, execution, storage, client and TUI crates do
not depend on Meros or the adapter.

- Source: crates.io, repository <https://github.com/MCB-SMART-BOY/meros>
- Direct dependency: `meros-core` 0.3.0, pinned exactly as `=0.3.0`
- All Meros packages declare the dual license `MIT OR Apache-2.0`
- mcbtodo uses the **Apache-2.0** option; the root `LICENSE` contains the
  Apache License 2.0 text
- No Meros source code, documentation, or fixtures are copied into mcbtodo;
  Meros is consumed only as Cargo registry dependencies

Crates resolved in `Cargo.lock` on 2026-12-15 (all from crates.io, all
`MIT OR Apache-2.0`, all with the repository URL above):

| Package | Version |
| --- | --- |
| `meros-core` | 0.3.0 |
| `meros-codec` | 0.2.0 |
| `meros-codec-csr` | 0.1.0 |
| `meros-derivation` | 0.2.0 |
| `meros-derivation-transitive` | 0.2.0 |
| `meros-object` | 0.2.0 |
| `meros-provenance` | 0.1.0 |
| `meros-query` | 0.2.0 |
| `meros-query-indexed` | 0.2.0 |
| `meros-relation` | 0.2.0 |
| `meros-schema` | 0.2.0 |
| `meros-scope` | 0.4.0 |
| `meros-store` | 0.3.0 |
| `meros-store-memory` | 0.3.0 |
| `meros-transaction` | 0.2.0 |
| `meros-types` | 0.2.0 |

The published 0.3.0 `.crate` archives inspected on 2026-12-15 declare these
license fields in Cargo metadata but contain no `LICENSE` or `NOTICE` file and
no copyright header. There is therefore no upstream NOTICE text to copy at
present. The upstream packaging omission is pending correction; if upstream
adds NOTICE or copyright text, preserve it here and in release artifacts.
Before publishing a binary that links this adapter, include this attribution
record and the Apache-2.0 license text in the release review. See
[Licensing](licensing.md) and the [Meros integration
assessment](meros-integration.md).
