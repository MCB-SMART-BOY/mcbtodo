# Dependency Maintenance

Dependabot checks the Cargo workspace and GitHub Actions dependencies weekly.
It opens update pull requests but does not merge them automatically.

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

## Desktop GUI dependency (`gpui-kit`)

`mcbtodo-gui` depends on `gpui-kit`, a repackaging of pre-1.0 in-tree Zed GPUI
code and its component library. The workspace pins the 0.11 series, and the
package stays unpublished until Zed ships standalone GPUI releases on
crates.io.

Dependabot updates to `gpui-kit` or its transitive `gpui-*` dependencies need
manual review against upstream changes: run `cargo xtask check`, then launch
`mcbtodo-gui` against a running `mcbtodo-daemon` and confirm the window opens,
the month grid, day agenda and timer bar render live data, and daemon-offline
retry still works before merging.
