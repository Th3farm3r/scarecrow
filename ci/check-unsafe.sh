#!/bin/sh
# Fails if `unsafe` is used as code outside crates/sc-pow, or if a crate other
# than sc-pow does not forbid it.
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
