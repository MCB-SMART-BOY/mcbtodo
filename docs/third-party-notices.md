# Third-Party Notices

This file records third-party material used by the workspace where attribution
or license handling needs to be visible outside Cargo metadata. The project's
own code and documentation remain under Apache-2.0 as stated in the root
[`LICENSE`](../LICENSE).

## Separate desktop preview

The [GUI manifest](../gui/Cargo.toml) uses [gpui-kit](https://github.com/longbridge/gpui-kit)
0.11.0 (Apache-2.0) and its bundled assets. The [GUI lockfile](../gui/Cargo.lock)
is independent of the headless workspace. The default Linux package excludes
the desktop renderer. Review the transitive licenses and bundled asset notices
before publishing a desktop package.

## Vault parse cache

The Vault uses [blake3](https://github.com/BLAKE3-team/BLAKE3) 1.8.7 for
content fingerprints and keyed authentication. The newly resolved dependencies
include [constant_time_eq](https://github.com/cesarb/constant_time_eq) 0.4.2
and [cpufeatures](https://github.com/RustCrypto/utils) 0.3.1. This workspace
uses the Apache-2.0 option for all three. The release archive carries the
license text at `usr/share/licenses/mcbtodo/LICENSE`.

## Meros WorkUnit graph and runtime

[Meros](https://github.com/MCB-SMART-BOY/meros) provides two entry points.
`mcbtodo-domain` uses the standalone `meros-dag` library in every build.
`mcbtodo-meros-adapter` uses the `meros` facade with `runtime`. The application
exposes the adapter through `meros-graph`, enabled by default for the CLI and Daemon.

The following packages are resolved from crates.io by Cargo.lock. All declare
`MIT OR Apache-2.0`. mcbtodo uses the **Apache-2.0** option.

| Package | Version |
| --- | --- |
| `meros` | 0.3.1 |
| `meros-dag` | 0.1.0 |
| `meros-core` | 0.4.1 |
| `meros-codec` | 0.3.1 |
| `meros-codec-csr` | 0.2.0 |
| `meros-derivation` | 0.3.0 |
| `meros-derivation-transitive` | 0.3.0 |
| `meros-object` | 0.2.0 |
| `meros-provenance` | 0.1.0 |
| `meros-query` | 0.3.0 |
| `meros-query-indexed` | 0.3.0 |
| `meros-relation` | 0.3.1 |
| `meros-schema` | 0.2.1 |
| `meros-scope` | 0.4.1 |
| `meros-store` | 0.4.0 |
| `meros-store-memory` | 0.4.1 |
| `meros-transaction` | 0.3.0 |
| `meros-types` | 0.2.1 |

The Meros checkout contains `LICENSE-APACHE` and `LICENSE-MIT`. Its tracked
files included no separate `NOTICE` on the review date. The Linux binary
archive carries the Apache-2.0 text at `usr/share/licenses/mcbtodo/LICENSE`.
Review the exact Meros revision and any updated notices when preparing a
release. See [Meros release inputs](licensing.md#meros-release-inputs).
