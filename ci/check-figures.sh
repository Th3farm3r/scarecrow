#!/bin/sh
# Fails if a text for people says what the code does not, or if a decision
# that a later one replaced does not say so (Q165).
#
#   ci/check-figures.sh
set -eu
cd "$(dirname "$0")/.."
status=0

# memory.rs: 2,400 MiB free, which is 2.5 GB.
found=$(grep -niE '(mine|miner|mining)[^.]*[^0-9.]2(\.4)? GB|needs 2(\.4)? GB of memory more' README.md docs/*.md || true)
if [ -n "$found" ]; then
    echo "The miner needs about 2.5 GB of free memory:"
    echo "$found"
    status=1
fi

# Each of these was replaced, and must point to what replaced it.
for decision in Q46 Q95 Q96 Q99 Q102; do
    section=$(awk -v head="### $decision." 'index($0, head) == 1 { on = 1; next } on && /^##/ { exit } on' DECISIONS.md)
    if ! echo "$section" | grep -q '^> Ruling:'; then
        echo "$decision was replaced, and does not say so"
        status=1
    fi
done

[ "$status" -eq 0 ] && echo "the figures match the code, and replaced decisions say so"
exit "$status"
