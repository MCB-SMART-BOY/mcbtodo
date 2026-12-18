# Distribution

Distribution recipes and release helpers live here. `examples/` contains
user walkthroughs and `tests/fixtures/vault/` holds shared test inputs. Keep
personal Vaults, local configuration, credentials, and runtime state out of
version control and distribution inputs.

## Release source

From a checkout at an approved release tag with no tracked changes, run the
source archive helper with the matching version:

```sh
distro/release/create-source-archive.sh 0.2.3
```

The helper archives the tag's `Cargo.toml`, `Cargo.lock`, `LICENSE`,
`README.md`, `.cargo/`, `apps/`, `crates/`, and `xtask/` and writes a SHA-256
sidecar under `target/dist/`. The custom archive omits `examples/`, `tests/`,
and `distro/`. AUR and upstream Nix recipes should pin this exact attached
source asset. GitHub generates its automatic archives from the tagged
tree, which includes the tracked examples and fixtures.

The release-preparation workflow stages `mcb`, `mcbtodo`, `mcbtodo-daemon`,
`mcbtodo-worker`, the systemd user unit and the Apache-2.0 license in Linux
archives for x86_64 and aarch64. The package smoke test runs `mcb today`,
`next`, `show` and `why` against the extracted daemon in a temporary workspace.
It also compares `mcb show` and `mcbtodo show` on the same workspace version.
CI retains the archives and their checksums as artifacts. Uploading
the reviewed source and binary assets to the matching GitHub Release is a
separate, authorized step.

The two CLI names ship together. Before installing, check whether another
package owns `mcb` on the target system. The v0.1.0 archives predate the
short entry point.

The [Linux installation replay and report](../evidence/phase8-linux-install/report.md)
record a locked, offline build, native archive checks, and a Cargo install,
upgrade, uninstall, and reinstall in a disposable prefix and home.

## crates.io

The repository's [release-preparation workflow](../.github/workflows/release-preparation.yml)
validates a version tag; it does not publish crates or create a GitHub Release.
Before publishing, require that workflow and the normal CI checks to have
completed successfully for the exact commit named by the release tag. A
successful manual workflow dispatch against another ref is not evidence for
the tag.

The publisher requires a clean Git worktree, including no untracked files, and
requires `HEAD` to be exactly the `v<workspace-version>` tag. Review all
published package archives, third-party notices, and the dependency order
before running it. To inspect the guarded order without uploading:

```sh
distro/crates/publish.sh --plan
```

The first crates.io release is sequential: a crate that depends on another
`mcbtodo` crate cannot be published until the dependency is available in the
registry index. The script orders publishable workspace packages by
their Cargo dependencies and waits between dependency groups for index
propagation. `mcbtodo-xtask` is repository tooling and is not published.

Each successful upload is permanent for that crate version. If a command
fails, stop and check crates.io for the exact version before retrying; the
client may have received an error after the upload was accepted. Once the
registry state is confirmed, resume with `--from <package>` at the first
package that is not yet published. The operator is responsible for confirming
that every earlier dependency version is available. The script intentionally
does not guess registry state or automatically retry an uncertain upload.

Publishing requires an authorized crates.io login/token and explicit
confirmation at the prompt. Do not publish until the release tag's validation
workflow and CI are green, every package version matches the tag, and the
package-content review is complete.

## Linux distributions

- [AUR](aur/): Arch Linux source package built from the versioned source
  archive. Run `distro/aur/check.sh --static` before submission. The final
  recipe needs the real source archive checksum and the maintainer's AUR
  identity. `--build` also requires an Arch environment with `makepkg`.
- [Nix](nix/): shared Nix expression plus NUR and nixpkgs entry points. NUR
  requires a dedicated package repository and a submission to the NUR
  registry. nixpkgs requires a package pull request. The local entry points
  filter the checkout to the same top-level paths as the custom archive.
  They can still pick up local additions within those paths. Upstream
  recipes need the verified hash of the custom source archive attached to
  the matching GitHub Release.

Never invent or reuse a checksum from a different archive. Publish or submit
only after the matching release exists. A nixpkgs pull request is a submission
for review, not evidence that the package has been accepted or merged.

## Release status

### v0.2.3

The [0.2.3 release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.2.3)
uses commit `7f54327`. It explicitly releases shared Vault locks even when
a child process inherits an open descriptor. Use the same patch version
for the CLI, Daemon and worker. Pause external editors and synchronization
during migration and recovery.

- [Tag CI](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50311712236)
  and [release preparation](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50311712570)
  cover the tagged commit. The v0.2.2 candidate was superseded after a
  fixture check caught a stale snapshot ID. The ID includes the exporter
  version. Regenerate both complete snapshot examples on each version bump.
- The release ships the source archive and the Linux x86_64 and aarch64
  archives with individual checksums. The source SHA-256 is
  `61b4d3473e0cb7ac04ed9eb37457f2bb516643f3a9efc53c79fa290af76ead74`.
- [mcbtodo](https://crates.io/crates/mcbtodo/0.2.3) and the other 16
  publishable crates use 0.2.3. The [AUR recipe](aur/README.md#v023-status)
  pins the same source. See the [release notes](../docs/release-0.2.md).

### v0.2.1

The [v0.2.1 release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.2.1)
was published on 2026-12-18 from `407b963` after
[tag CI](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50307031238)
and [package validation and Linux builds](https://github.com/MCB-SMART-BOY/mcbtodo/actions/runs/50307031202).
The v0.2.0 candidate exposed a Windows stack limit during command parsing.
The 0.2.1 release fixed that Windows issue.

- Linux x86_64, Linux aarch64 and the custom source archive each have
  a SHA-256 sidecar. The source SHA-256 is
  `2643a72e88d2e43db22d2dbb048408ee470be738122d525f99fc2443cde52133`.
- All 17 publishable crates are available at 0.2.1, including
  [mcbtodo](https://crates.io/crates/mcbtodo/0.2.1), the client, TUI, plugin
  and Meros adapter. Builds resolve the Meros 0.3 facade with the runtime
  feature from crates.io. See [release inputs](../docs/licensing.md).
- The [AUR package](https://aur.archlinux.org/packages/mcbtodo) was
  `0.2.1-1`. See the [build record](aur/README.md#v021-status).
- The desktop preview remains in a separate workspace in the full checkout.
  See the [release notes](../docs/release-0.2.md) for upgrade precautions.

### v0.1.0

`v0.1.0` was published on 2026-11-23 with the custom source archive and
CI-built Linux x86_64 and aarch64 archives, each with a checksum sidecar.
The custom source archive SHA-256 is
`fb15e9fae29a69b8b6852bb2c05926e718ac01195833ee65be52e8e2fc2ef037`.
See the [v0.1.0 GitHub Release](https://github.com/MCB-SMART-BOY/mcbtodo/releases/tag/v0.1.0).

Distribution channel checks for `v0.1.0` are dated 2026-11-23.

- The AUR package record lists `mcbtodo 0.1.0-1`. The recorded build
  verification covers AArch64. See the [AUR package](https://aur.archlinux.org/packages/mcbtodo)
  and [build record](aur/README.md#v010-status).
- The recorded crates.io publication covers the 13 publishable packages
  in the `v0.1.0` tag, including `mcbtodo` and `mcbtodo-daemon`.
- The recorded Nix evaluation passed and the build failed Cargo's
  `rust-version` check. NUR and nixpkgs remained pending before submission.
  See [Nix status](nix/README.md#v010-status).
