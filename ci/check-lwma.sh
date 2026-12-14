#!/bin/sh
# Checks the LWMA-1 test vectors against the published reference.
#
# 1. The reference file is the published text: its hash matches the one
#    recorded when it was fetched.
# 2. A generator that compiles that text unchanged reproduces the committed
#    vectors for both chains.
#
# The Rust tests then require the Rust code to match every vector.
#
# Run with REGENERATE=1 to rewrite the committed vectors instead of comparing.
set -eu
cd "$(dirname "$0")/.."

vectors=crates/sc-pow/tests/vectors
work=target/lwma-check
reference_sha256=83c776735e6a1388941f81d2e2d7da40f12198a6df2ba0001003bed4b44dac23

actual=$(sha256sum "$vectors/lwma1_reference.cpp" | cut -d' ' -f1)
if [ "$actual" != "$reference_sha256" ]; then
    echo "lwma1_reference.cpp has changed: its SHA-256 is $actual" >&2
    exit 1
fi
echo "The LWMA-1 reference is the published text, unchanged."

rm -rf "$work"
mkdir -p "$work"
c++ -std=gnu++17 -O2 -Wall -Wextra -Werror -o "$work/lwma1_vectors" "$vectors/lwma1_vectors.cpp"

for chain in blocks shares; do
    "$work/lwma1_vectors" "$chain" >"$work/lwma1_$chain.txt" 2>"$work/lwma1_$chain.log"
    if [ "${REGENERATE:-0}" = 1 ]; then
        cp "$work/lwma1_$chain.txt" "$vectors/lwma1_$chain.txt"
        echo "$chain: vectors rewritten."
    elif ! cmp -s "$work/lwma1_$chain.txt" "$vectors/lwma1_$chain.txt"; then
        echo "$chain: the committed LWMA-1 vectors do not match the reference" >&2
        exit 1
    else
        count=$(wc -l <"$vectors/lwma1_$chain.txt" | tr -d ' ')
        echo "$chain: the reference reproduces all $count committed vectors."
    fi
done
