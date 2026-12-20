# Third-Party Notices

This file records third-party material used by the workspace where attribution
or license handling needs to be visible outside Cargo metadata. The project's
own code and documentation remain under Apache-2.0 as stated in the root
[`LICENSE`](../LICENSE).

## Local model discovery

The client uses the Apache-2.0 option for `ureq` 3.6.0,
`ureq-proto` 0.7.2, `utf8-zero` 0.8.1, `percent-encoding` 2.3.2,
`http` 1.6.0 and `httparse` 1.10.1. The MIT license for
[bytes 1.12.2](https://crates.io/crates/bytes/1.12.2) follows.

```text
Copyright (c) 2018 Carl Lerche

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## Vault parse cache

The Vault uses [blake3](https://github.com/BLAKE3-team/BLAKE3) 1.8.9 for
content fingerprints and keyed authentication. The newly resolved dependencies
include [constant_time_eq](https://github.com/cesarb/constant_time_eq) 0.6.2
and [cpufeatures](https://github.com/RustCrypto/utils) 0.3.2. This workspace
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
