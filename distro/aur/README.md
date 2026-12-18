# Arch Linux (AUR)

`PKGBUILD` builds all binaries in the CLI, daemon and worker packages from
the source archive attached to the matching GitHub Release. It installs

- `mcb`, `mcbtodo`, `mcbtodo-daemon` and `mcbtodo-worker` under `/usr/bin`
- `mcbtodo-daemon.service` under `/usr/lib/systemd/user`
- the project Apache-2.0 license under `/usr/share/licenses/mcbtodo`

Check for an existing owner of `/usr/bin/mcb` before installation. Run
`mcb help today` after installation. Cargo resolves Meros from crates.io
using the lockfile included in the release source.

The service is a user service. Package installation does not enable or start it;
users may manage it with `systemctl --user`.

The repository's Apache-2.0 license covers the package recipe and helper files;
the package installs the same license from the tagged source archive.

## Local checks

Run the metadata and syntax check on any machine with Arch `makepkg`:

```sh
distro/aur/check.sh --static
```

This checks shell syntax and verifies the committed `.SRCINFO` matches
`makepkg --printsrcinfo`. It does not fetch sources or assert that a release
exists.

For a new release, after the matching `v<version>` GitHub Release contains
the upstream source asset `mcbtodo-<version>-source.tar.gz`:

1. Set `pkgver` to the released version.
2. Update `sha256sums` with the SHA-256 from that exact
   attached source asset. Do not use a checksum for GitHub's automatically
   generated tag archive or for a different release file.
3. Regenerate `.SRCINFO` with `makepkg --printsrcinfo > .SRCINFO`.
4. Run `distro/aur/check.sh --static`.
5. On Arch Linux with the `cargo` build dependency available, run
   `distro/aur/check.sh --build`; then inspect the generated package with
   `namcap`.
6. Before submission, check both the official Arch package database and AUR
   for an existing package with this name. If it is available, follow AUR's
   duplicate/adoption rules instead of creating a duplicate.
7. Check the SPDX identifier, the license in the source archive and the
   installed license file against the tagged project. The Arch packaging
   repository check in `pkgctl license check` expects an Arch Linux
   Contributors 0BSD license for the recipe. This project's recipe retains
   the repository's Apache-2.0 license.

## v0.2.3 Status

The [AUR package](https://aur.archlinux.org/packages/mcbtodo) pins the
[0.2.3 release source](../README.md#v023). The AArch64 package passed
workspace, interrupted apply and undo, MCP shared plan and scheduling
checks. The user service and license match the tagged files. Verify
shared library ownership directly on AArch64 when namcap reports missing
libraries for a working binary.

## v0.2.1 Status

`mcbtodo 0.2.1-1` pins the [release source](../README.md#v021). The
AArch64 package built with `makepkg` and passed the packaged workspace,
MCP plan, interrupted commit and undo recovery checks. The four binaries,
service and license were checked in the extracted package. The x86_64
release archive was built and smoke-tested on its native Linux CI runner.
The source hash is recorded in both `PKGBUILD` and `.SRCINFO`.

## v0.1.0 Status

`mcbtodo 0.1.0-1` is published in the AUR. The recipe pins the source
archive SHA-256
`fb15e9fae29a69b8b6852bb2c05926e718ac01195833ee65be52e8e2fc2ef037`.
The archive sidecar, static metadata check, and an AArch64 `makepkg` build
were verified before submission. `namcap` was unavailable and was not run.
