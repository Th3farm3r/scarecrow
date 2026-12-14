#!/bin/sh
# Fails if `unsafe` is used as code outside the RandomX binding, which is
# crates/sc-pow/src/randomx, or if a crate other than sc-pow does not forbid it.
set -eu
cd "$(dirname "$0")/.."

status=0

# The lint name `unsafe_code` and comment lines are not uses of the keyword.
hits=$(grep -rnw --include='*.rs' 'unsafe' crates \
    | grep -v '^crates/sc-pow/' \
    | grep -v -E '^[^:]+:[0-9]+:[[:space:]]*//' || true)
if [ -n "$hits" ]; then
    echo "unsafe found outside crates/sc-pow:"
    echo "$hits"
    status=1
fi

# Inside sc-pow, only the binding module may use it.
hits=$(grep -rnw --include='*.rs' 'unsafe' crates/sc-pow \
    | grep -v '^crates/sc-pow/src/randomx/' \
    | grep -v '^crates/sc-pow/vendor/' \
    | grep -v -E '^[^:]+:[0-9]+:[[:space:]]*//' || true)
if [ -n "$hits" ]; then
    echo "unsafe found in sc-pow outside src/randomx:"
    echo "$hits"
    status=1
fi
if ! grep -q '^#!\[deny(unsafe_code)\]' crates/sc-pow/src/lib.rs; then
    echo "crates/sc-pow/src/lib.rs does not deny unsafe_code"
    status=1
fi
if [ "$(grep -c 'allow(unsafe_code)' crates/sc-pow/src/lib.rs)" -ne 1 ] \
    || grep -rn 'allow(unsafe_code)' crates --include='*.rs' | grep -v '^crates/sc-pow/src/lib.rs:' | grep -v '^crates/sc-pow/vendor/' | grep -q .; then
    echo "unsafe_code may be allowed once, on the randomx module of sc-pow"
    status=1
fi

for root in crates/*/src/lib.rs crates/*/src/main.rs; do
    [ -f "$root" ] || continue
    case "$root" in crates/sc-pow/*) continue ;; esac
    if ! grep -q '^#!\[forbid(unsafe_code)\]' "$root"; then
        echo "$root does not forbid unsafe_code"
        status=1
    fi
done

[ "$status" -eq 0 ] && echo "ok"
exit "$status"
