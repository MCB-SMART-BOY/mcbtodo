# License and Third-Party Material

The maintainer identifies this project as original software they authored.
No ownership certificate, rights attestation, or private ownership evidence is
required for the project.

The project is distributed under the Apache License, Version 2.0, as stated in
the repository's [`LICENSE`](../LICENSE) and Cargo package metadata. Keep the
license text at the repository root so Cargo packages and source distributions
can include it. The Linux binary archive includes the same text at
`usr/share/licenses/mcbtodo/LICENSE`.

## Third-Party Material

For code, documentation, fixtures, images, generated assets, and dependencies
that come from outside this project:

- Keep the source and applicable license identifiable.
- Preserve required copyright, attribution, and notice text.
- Check that redistribution terms are compatible with the intended package
  and release.
- Do not include material with unclear or incompatible terms until resolved.

These checks apply to third-party material; they are not a request for the
maintainer to prove ownership of their original work. Release checks are
described in the [release preparation workflow](../.agents/workflows/release.md).

Keep the tracked user walkthrough and test fixtures suitable for public use.
The same source and license review applies to external material used in
examples or fixtures. Keep personal Vault data, backups, credentials, local
configuration, and runtime state out of the repository and release inputs.

The development-only `xtask` uses `vt100` (MIT) from the `vt100-rust`
repository for its PTY smoke tests. Cargo records `vte` (Apache-2.0 OR MIT)
and `arrayvec` (MIT OR Apache-2.0) as transitive dependencies. The distributed
application binaries do not use this parser.

The `mcbtodo-meros-adapter` crate depends on `meros-core` 0.3.0 (pinned
exactly as `=0.3.0`) and 15 transitive `meros-*` crates from crates.io; all
declare `MIT OR Apache-2.0`. It is enabled behind the optional `meros-graph`
feature (default on for `mcbtodo-application`, `mcbtodo` and
`mcbtodo-daemon`), so release binaries link Meros on the Daemon WorkUnit
graph query path. mcbtodo takes the Apache-2.0
option, keeps the root Apache-2.0 license text, and records
package/version/license attribution in
[third-party notices](third-party-notices.md) and release reviews. The
published Meros 0.3.0 crate archives inspected on 2026-12-15 contain no
`LICENSE`, `NOTICE` or copyright header; no upstream NOTICE text is required
to be copied, but the missing upstream license file is tracked in the [Meros
integration assessment](meros-integration.md). See the third-party notice for
attribution requirements when distributing binaries that link the adapter.
