#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 ]]; then
    echo "Usage: bash $0 ARCHIVED_PATCH NEW_EVIDENCE_DIR" >&2
    exit 2
fi
cd "$(git -C "$(dirname "$0")" rev-parse --show-toplevel)"
baseline=613fd5899b13124b5cbd05815e898be0de810d16
patch_hash=2577cf413e271a836d78b615176821db2bba8a0a61a3166bd56f114c21513e4d
expected_tree=1fe9e74389d365e722a839d3df31d563686d0b98
expected_commit=978073c96bc15894d33d0eab735bc505ca93982d
patch_file=$(realpath "$1")
if [[ $(sha256sum < "$patch_file" | cut -d' ' -f1) != "$patch_hash" ]]; then
    echo "Archived #34 patch SHA-256 does not match $patch_hash" >&2
    exit 1
fi
mkdir -p target
mkdir "$2"
evidence=$(realpath "$2")
cp "$patch_file" "$evidence/candidate.patch"
printf '%s  candidate.patch\n' "$patch_hash" > "$evidence/patch.sha256"
index_dir=$(mktemp -d)
trap 'rm -rf -- "$index_dir"' EXIT
export GIT_INDEX_FILE="$index_dir/index"
git read-tree "$baseline"
git apply --cached --check "$evidence/candidate.patch"
git apply --cached "$evidence/candidate.patch"
tree=$(git write-tree)
if [[ "$tree" != "$expected_tree" ]]; then
    echo "Reconstructed tree $tree does not match $expected_tree" >&2
    exit 1
fi
unset GIT_INDEX_FILE
export GIT_AUTHOR_NAME='mcbtodo fixture reconstruction' GIT_AUTHOR_EMAIL=fixture@localhost
export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME" GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"
export GIT_AUTHOR_DATE='2026-11-25T16:00:00+08:00'
export GIT_COMMITTER_DATE="$GIT_AUTHOR_DATE"
candidate=$(git -c commit.gpgSign=false -c i18n.commitEncoding=UTF-8 \
    commit-tree "$tree" -p "$baseline" -m 'Reconstruct #34 archived WorkItem read candidate')
if [[ "$candidate" != "$expected_commit" ]]; then
    echo "Reconstructed commit $candidate does not match $expected_commit" >&2
    exit 1
fi
git cat-file -p "$candidate" > "$evidence/candidate.commit"
printf 'baseline=%s\ncandidate=%s\ncandidate_tree=%s\npatch_sha256=%s\n' \
    "$baseline" "$candidate" "$tree" "$patch_hash" | tee "$evidence/revisions.txt"

build_source=$(mktemp -d "$PWD/target/native-workitems-source.XXXXXXXX")
trap 'rm -rf -- "$index_dir" "$build_source"' EXIT
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
mkdir "$build_source/baseline" "$build_source/candidate"
git archive "$baseline" | tar -x -C "$build_source/baseline"
git archive "$candidate" | tar -x -C "$build_source/candidate"
{
    date --iso-8601=seconds
    uname -srm
    lscpu
    free -b
    findmnt -no FSTYPE -T "$evidence"
    findmnt -no FSTYPE -T "${TMPDIR:-/tmp}"
    rustc -vV
    cargo -V
    uv --version
    git --version
    printf 'CARGO_BUILD_JOBS=%s\n' "$CARGO_BUILD_JOBS"
} > "$evidence/environment.txt"

for revision in candidate baseline; do
    # Cargo may reuse a workspace binary for a different archived revision
    # when source mtimes are restored. Give every build its own target.
    export CARGO_TARGET_DIR="$evidence/build-$revision"
    status=0
    (
        cd "$build_source/$revision"
        set -x
        cargo build --locked --release --bin mcbtodo
    ) > "$evidence/$revision-build.log" 2>&1 || status=$?
    printf '%s release build exit=%s\n' "$revision" "$status" | tee -a "$evidence/build-status.txt"
    [[ "$status" == 0 ]]
    cp "$CARGO_TARGET_DIR/release/mcbtodo" "$evidence/mcbtodo-$revision"
done
(cd "$evidence" && sha256sum mcbtodo-{candidate,baseline} > binaries.sha256)
if cmp -s "$evidence/mcbtodo-candidate" "$evidence/mcbtodo-baseline"; then
    echo "Candidate and baseline binaries are byte-identical" >&2
    exit 1
fi
