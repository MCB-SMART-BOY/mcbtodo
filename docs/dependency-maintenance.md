# Dependency Maintenance

Dependabot checks the Cargo workspace and GitHub Actions dependencies weekly.
It opens update pull requests but does not merge them automatically.

Meros development follows the latest stable Rust and the adjacent
`../meros/crates/meros` facade with its `runtime` feature. Keep both
repositories side by side. Cargo resolves the local manifests even when
building a command without default features. The lockfile records versions
but does not pin path contents. Record both source revisions for experiments.
Adapt callers and [dependency tests](../xtask/tests/dependency_boundary.rs)
together when an interface changes. Recheck [notices](third-party-notices.md)
when the graph changes.

Development CI checks out both repositories. Release preparation verifies
all extracted packages against registry dependencies. The registry facade
must include the runtime feature and the APIs in use before that check can
pass. See [release constraints](licensing.md).

For each update:

1. Review the upstream change and any security advisory relevant to the
   dependency.
2. Run `cargo xtask check` and
   `cargo run --locked -- --vault examples/vault --timezone Asia/Shanghai validate`.
3. For package or build-tool updates, run the package and smoke checks from
   `.agents/workflows/release.md` that apply to the changed dependency.
4. Preserve immutable GitHub Action references. Review both the updated commit
   SHA and its version comment.
5. Merge only through the repository's configured review and status-check
   policy. Do not enable automatic merging solely because the checks pass.

Dependabot configuration does not establish branch protection or reviewer
ownership. Those controls must be configured and verified in the GitHub
repository settings once the canonical repository and maintainer policy are
established.
