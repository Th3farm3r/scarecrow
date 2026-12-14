#!/bin/sh
# Guards the runtime boundary. sc-runtime must compile to WASM, must not use
# the standard library and must link no cryptography: it depends on
# sc-primitives and on nothing else in the workspace.
set -eu
cd "$(dirname "$0")/.."

cargo build --locked --quiet --package sc-runtime --target wasm32-unknown-unknown

if ! grep -q '^#!\[no_std\]' crates/sc-runtime/src/lib.rs; then
    echo "sc-runtime must be no_std, so it cannot reach a clock, a file or randomness" >&2
    exit 1
fi

tree=$(cargo tree --locked --package sc-runtime --edges normal --prefix none | sort -u)
forbidden=$(printf '%s\n' "$tree" | grep -E '^(sc-crypto|sc-chain|sc-pow|sc-sharechain|sc-net|aws-lc|sha3|sha2|ml-dsa|keccak|rand|getrandom|bech32) ' || true)
if [ -n "$forbidden" ]; then
    echo "sc-runtime must link no cryptography and no host crate, but depends on:" >&2
    printf '%s\n' "$forbidden" >&2
    exit 1
fi

direct=$(cargo tree --locked --package sc-runtime --edges normal --depth 1 --prefix none | tail -n +2 | cut -d' ' -f1 | sort -u | tr '\n' ' ')
if [ "$direct" != "sc-primitives " ]; then
    echo "sc-runtime may depend only on sc-primitives, but depends on: $direct" >&2
    exit 1
fi

echo "sc-runtime builds for wasm32-unknown-unknown, is no_std and links no cryptography."
