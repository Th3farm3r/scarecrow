#!/bin/sh
# Builds the release files of the current commit in a container, so that
# anyone gets the same bytes. Needs podman or docker, and an x86-64 machine.
#
#   release/build.sh [output directory, default: target/release-files]
#
# Only committed files go in. The container image is pinned by its digest and
# the Rust toolchain by its version; release/build-inside.sh does the work.
set -eu
cd "$(dirname "$0")/.."

# docker.io/library/rust:1.100.1-bookworm, for linux/amd64
image=docker.io/library/rust@sha256:e8e9a26557403bec5a37ba8b0c3f57ec0992f984ade7dee820071ab418a86b85

out=${1:-target/release-files}
engine=${CONTAINER_ENGINE:-$(command -v podman || command -v docker || true)}
if [ -z "$engine" ]; then
    echo "podman or docker is needed" >&2
    exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
    echo "there are changes that are not committed; the build uses commits only" >&2
    exit 1
fi

work=$(mktemp -d)
container=
clean_up() {
    [ -z "$container" ] || "$engine" rm -f "$container" >/dev/null
    rm -rf "$work"
}
trap clean_up EXIT

release/export-source.sh "$work/source"

# The registry turns visitors away when it is busy, so this asks a few times.
for wait in 20 60 180 0; do
    "$engine" image inspect "$image" >/dev/null 2>&1 && break
    "$engine" pull --platform linux/amd64 "$image" && break
    [ "$wait" -gt 0 ] || exit 1
    sleep "$wait"
done
container=$("$engine" create --platform linux/amd64 --workdir / \
    --env "SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)" \
    "$image" sh /build/source/release/build-inside.sh)
"$engine" cp "$work" "$container:/build"
"$engine" start --attach "$container"
mkdir -p "$out"
"$engine" cp "$container:/build/out/." "$out"

release/check-paths.sh "$out"/scarecrow-*.tar.gz
echo "commit $(git rev-parse HEAD)"
cat "$out/SHA256SUMS"
