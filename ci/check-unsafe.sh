#!/bin/sh
# Fails if `unsafe` is used as code outside its three places, or if a crate does
# not forbid it. The places are the RandomX binding, crates/sc-pow/src/randomx,
# and the system calls of sc-private-file: those that make a file private and
# lower a thread's priority on Windows, crates/sc-private-file/src/windows.rs,
# and the one that lowers a thread's priority on Linux,
# crates/sc-private-file/src/linux.rs.
set -eu
cd "$(dirname "$0")/.."

status=0

# The lint name `unsafe_code` and comment lines are not uses of the keyword.
hits=$(grep -rnw --include='*.rs' 'unsafe' crates \
    | grep -v '^crates/sc-pow/' \
    | grep -v '^crates/sc-private-file/src/windows.rs:' \
    | grep -v '^crates/sc-private-file/src/linux.rs:' \
    | grep -v -E '^[^:]+:[0-9]+:[[:space:]]*//' || true)
if [ -n "$hits" ]; then
    echo "unsafe found outside its three places:"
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
# Each allows it only on its modules: sc-pow on one, sc-private-file on its
# Windows and its Linux module.
for allowed in crates/sc-pow/src/lib.rs:1 crates/sc-private-file/src/lib.rs:2; do
    root=${allowed%:*}
    if ! grep -q '^#!\[deny(unsafe_code)\]' "$root"; then
        echo "$root does not deny unsafe_code"
        status=1
    fi
    if [ "$(grep -c 'allow(unsafe_code)' "$root")" -ne "${allowed#*:}" ]; then
        echo "$root must allow unsafe_code ${allowed#*:} time(s), on the modules that need it"
        status=1
    fi
done
if grep -rn 'allow(unsafe_code)' crates --include='*.rs' \
    | grep -v -E '^crates/(sc-pow|sc-private-file)/src/lib.rs:' | grep -v '^crates/sc-pow/vendor/' | grep -q .; then
    echo "unsafe_code is allowed outside sc-pow and sc-private-file"
    status=1
fi

for root in crates/*/src/lib.rs crates/*/src/main.rs; do
    [ -f "$root" ] || continue
    case "$root" in crates/sc-pow/* | crates/sc-private-file/*) continue ;; esac
    if ! grep -q '^#!\[forbid(unsafe_code)\]' "$root"; then
        echo "$root does not forbid unsafe_code"
        status=1
    fi
done

[ "$status" -eq 0 ] && echo "ok"
exit "$status"
