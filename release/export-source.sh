#!/bin/sh
# Writes the files of the current commit, and of the RandomX submodule at the
# commit it is pinned to, to a new directory.
set -eu
cd "$(dirname "$0")/.."
target=$1
submodule=crates/sc-pow/vendor/RandomX
pinned=$(git rev-parse "HEAD:$submodule")

mkdir -p "$target/$submodule"
git archive HEAD | tar -x -C "$target"
git -C "$submodule" archive "$pinned" | tar -x -C "$target/$submodule"
