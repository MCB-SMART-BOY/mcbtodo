# Third-Party Notices

This file records third-party material used by the workspace where attribution
or license handling needs to be visible outside Cargo metadata. The project's
own code and documentation remain under Apache-2.0 as stated in the root
[`LICENSE`](../LICENSE).

## Desktop workspace

The [GUI manifest](../desktop/Cargo.toml) uses [gpui-kit](https://github.com/longbridge/gpui-kit)
0.11.0 (Apache-2.0) and its bundled assets. The [GUI lockfile](../desktop/Cargo.lock)
is independent of the headless workspace. The Arch desktop build embeds
Lucide icons via `gpui-kit-assets` 0.11.0 (Lucide 1.43.0). The complete
upstream ISC and Feather MIT notices are reproduced below. The unmodified
[option-ext 0.2.0 source](https://crates.io/crates/option-ext/0.2.0) is
available under [MPL 2.0](https://www.mozilla.org/MPL/2.0/).

## Local model discovery

The client uses the Apache-2.0 option for `ureq` 3.5.1,
`ureq-proto` 0.7.1, `utf8-zero` 0.8.1, `percent-encoding` 2.3.2,
`http` 1.5.0 and `httparse` 1.10.1. The MIT license for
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

## Icon notices from gpui-kit-assets 0.11.0

```text
ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

---

The following Lucide icons are derived from the Feather project:

airplay, alert-circle, alert-octagon, alert-triangle, aperture, arrow-down-circle, arrow-down-left, arrow-down-right, arrow-down, arrow-left-circle, arrow-left, arrow-right-circle, arrow-right, arrow-up-circle, arrow-up-left, arrow-up-right, arrow-up, at-sign, calendar, cast, check, chevron-down, chevron-left, chevron-right, chevron-up, chevrons-down, chevrons-left, chevrons-right, chevrons-up, circle, clipboard, clock, code, columns, command, compass, corner-down-left, corner-down-right, corner-left-down, corner-left-up, corner-right-down, corner-right-up, corner-up-left, corner-up-right, crosshair, database, divide-circle, divide-square, dollar-sign, download, external-link, feather, frown, hash, headphones, help-circle, info, italic, key, layout, life-buoy, link-2, link, loader, lock, log-in, log-out, maximize, meh, minimize, minimize-2, minus-circle, minus-square, minus, monitor, moon, more-horizontal, more-vertical, move, music, navigation-2, navigation, octagon, pause-circle, percent, plus-circle, plus-square, plus, power, radio, rss, search, server, share, shopping-bag, sidebar, smartphone, smile, square, table-2, tablet, target, terminal, trash-2, trash, triangle, tv, type, upload, x-circle, x-octagon, x-square, x, zoom-in, zoom-out

The MIT License (MIT) (for the icons listed above)

Copyright (c) 2013-present Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

```
