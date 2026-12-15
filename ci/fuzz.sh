#!/bin/sh
# Fuzzes the decoders of everything a peer can send, each for a while:
#
#   ci/fuzz.sh [seconds per target]      (default 60)
#
# Needs a nightly toolchain and cargo-fuzz (cargo install cargo-fuzz), which
# is why this is not part of ci/check.sh. A target that panics leaves the
# input in fuzz/artifacts/ and stops the script.
set -eu
cd "$(dirname "$0")/.."

seconds=${1:-60}
for target in block share transaction network; do
    printf '\n== Fuzzing %s for %s s\n' "$target" "$seconds"
    mkdir -p "fuzz/corpus/$target"
    cargo +nightly fuzz run "$target" "fuzz/corpus/$target" "fuzz/seeds/$target" -- \
        -max_total_time="$seconds" -max_len=1048576 -rss_limit_mb=4096
done
printf '\nNo target failed.\n'
