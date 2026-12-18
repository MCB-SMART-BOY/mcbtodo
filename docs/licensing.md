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

The [parse cache dependencies](third-party-notices.md#vault-parse-cache) use the Apache-2.0 option. Check their locked versions with the Vault package before release.

## Meros release inputs

`mcbtodo-meros-adapter` uses the `meros` facade with its `runtime` feature.
The application, CLI and Daemon enable `meros-graph` by default. The
[third-party notices](third-party-notices.md) record the Meros packages and
the Apache-2.0 license option used by mcbtodo.

Workspace builds resolve the adjacent checkout at `../meros/crates/meros`.
Cargo.lock records local package versions without a Git revision or checksum.
Record the Meros commit alongside the mcbtodo commit in release evidence.
Release preparation reuses the Meros revision from package validation for
both Linux binary builds.

Development CI checks the file list and license for every publishable crate
and builds archives for crates independent of Meros. Release preparation
still builds all extracted archives and runs the publication dry run. Cargo
removes local paths when packaging, so these steps require a compatible
registry release of `meros` with `runtime`. Check the published dependencies
and their notices again before distribution.

The tagged mcbtodo source archive omits the sibling checkout. A standalone
source build, including the AUR and Nix recipes, also needs a release
manifest and lockfile resolving the published facade or a matching Meros
source tree supplied at the sibling path.
