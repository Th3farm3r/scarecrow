#!/bin/sh
# Starts the node of a Windows release archive on this machine alone, asks it
# how it is, mines with it for a moment, and stops it.
set -eu
archive=$1
work=$(mktemp -d)
python -I -m zipfile -e "$(cygpath --windows "$archive")" "$(cygpath --windows "$work")"
# No real seed: a peer address where nothing listens. Git's shell on Windows
# would otherwise turn it into the path of a file. Alone, the miner needs
# --mine-alone.
MSYS2_ARG_CONV_EXCL='/ip4/' "$work"/*/scarecrowd.exe --data-dir "$(cygpath --windows "$work/data")" \
    --listen 127.0.0.1:28290 --seed /ip4/127.0.0.1/tcp/28291 --mine-alone 2>"$work/log" &
node=$!
trap 'kill "$node" 2>/dev/null || true; cat "$work/log"' EXIT

ask() { # method, parameters
    curl --fail --silent --show-error --retry 30 --retry-delay 1 --retry-all-errors \
        --header "Authorization: Bearer $(cat "$work/data/rpc-cookie" 2>/dev/null)" \
        --header "Content-Type: application/json" \
        --data "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"$1\",\"params\":$2}" \
        http://127.0.0.1:28281
    echo
}

for _ in $(seq 60); do [ -s "$work/data/rpc-cookie" ] && break; sleep 1; done
sleep 1
ask get_info '[]' | tee "$work/info"
grep -q '"randomx_jit":true' "$work/info"
grep -q '"enough_memory_to_mine":true' "$work/info"

# The address of a key in this repository's vectors, which anyone can spend from.
# After `tscrw1q`, these four letters are those of scheme 0x03, ML-DSA-87.
address=$(sed -n 's/.*\(tscrw1q[vdw0][0-9a-z]*\).*/\1/p' crates/sc-crypto/tests/vectors/crypto_vectors.txt | head -n 1)
[ -n "$address" ] || { echo "no address of an ML-DSA-87 key in the vectors"; exit 1; }
ask start_mining "[\"$address\",1]"
for _ in $(seq 120); do
    ask get_mining_status '[]' >"$work/status"
    grep -q '"hash_rate":0' "$work/status" || break
    sleep 1
done
cat "$work/status"
grep -q '"mining":true' "$work/status"
# Built ahead of its network's start, a release must wait for it and compute
# nothing until a minute before (Q145): that is what it should do then. It
# waits for the genesis time it was built with, or this fails.
begins=$(sed -n 's/.*"begins_at":\([0-9][0-9]*\).*/\1/p' "$work/status")
if [ -n "$begins" ] && [ "$begins" -gt "$(date +%s)" ]; then
    genesis=$(sed -n 's/^pub const GENESIS_TIMESTAMP: u64 = \([0-9_]*\);/\1/p' crates/sc-primitives/src/constants.rs | tr -d _)
    [ "$begins" -eq $((genesis - 59)) ] || { echo "it waits until $begins, not 59 s before the genesis, $genesis"; exit 1; }
    ask stop_mining '[]' | grep -q '"mining":false'
    echo "The release's node starts, and waits to mine until 59 s before its network's start, as it should before then."
    exit 0
fi
# Not "! grep": set -e lets a negated command fail without stopping.
if grep -q '"hash_rate":0' "$work/status"; then
    echo "The release's node computes no hashes."
    exit 1
fi
ask stop_mining '[]' | grep -q '"mining":false'
echo "The release's node starts, mines and stops."
