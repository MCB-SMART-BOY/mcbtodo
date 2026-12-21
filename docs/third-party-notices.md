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
| `meros` | 0.4.4 |
| `libmeros` | 0.1.1 |
| `meros-dag` | 0.1.1 |

The facade depends on [libmeros](https://github.com/MCB-SMART-BOY/libmeros)
for its storage, types and transaction implementation. The standalone SDK
sample uses only `meros-dag` from this list.

The Meros and libmeros repositories both include `LICENSE-APACHE` and
`LICENSE-MIT`. Their tracked files included no separate `NOTICE` on the
review date. The Linux binary archive carries the Apache-2.0 text at
`usr/share/licenses/mcbtodo/LICENSE`.
Review the exact Meros revision and any updated notices when preparing a
release. See [Meros release inputs](licensing.md#meros-release-inputs).

## Windows workspace access

The Windows build uses [winapi-util 0.1.11](https://crates.io/crates/winapi-util/0.1.11)
for file identities, [windows-permissions 0.2.4](https://crates.io/crates/windows-permissions/0.2.4)
for checking private access and [WinSafe 0.0.29](https://crates.io/crates/winsafe/0.0.29)
for durable file publication. These dependencies are used under the MIT license.
The author of windows-permissions is credited from its Cargo manifest.

```text
The MIT License (MIT)

Copyright (c) 2017 Andrew Gallant
Copyright (c) Daniel Dulaney

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

```text
Copyright (c) 2019-present, Rodrigo Cesar de Freitas Dias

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

## Android native bridge

The Android application uses the Apache-2.0 option for
[jni 0.22.5](https://crates.io/crates/jni/0.22.5),
[jni-macros 0.22.5](https://crates.io/crates/jni-macros/0.22.5),
[jni-sys 0.4.1](https://crates.io/crates/jni-sys/0.4.1),
[jni-sys-macros 0.4.1](https://crates.io/crates/jni-sys-macros/0.4.1)
and [simd_cesu8 1.2.1](https://crates.io/crates/simd_cesu8/1.2.1).
The APK includes the Apache-2.0 license and this notice in its assets.
