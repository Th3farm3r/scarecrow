#!/bin/sh
# Fails if tracked files hold home directory paths, or email addresses other
# than the security contact, or if a commit does not carry the project alias
# and a UTC timestamp. Then searches the history for the same.
set -eu
cd "$(dirname "$0")/.."

status=0
self=ci/check-anonymity.sh

paths=$(git grep -nI -E '/(home|Users)/[A-Za-z0-9._-]+|[A-Za-z]:\\Users\\' -- . ":!$self" ':!ci/scan-history.sh' || true)
if [ -n "$paths" ]; then
    echo "Home directory paths in tracked files:"
    echo "$paths"
    status=1
fi

emails=$(git grep -nI -E '[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}' -- . ":!$self" ':!ci/scan-history.sh' ':!Cargo.lock' \
    | grep -vE 'thefarm3r@proton\.me|journald@scarecrow\.conf' || true)
if [ -n "$emails" ]; then
    echo "Email addresses in tracked files:"
    echo "$emails"
    status=1
fi

if git rev-parse --verify -q HEAD >/dev/null; then
    bad=$(git log --format='%h %ae %ce %ad %cd' --date=format:'%z' \
        | grep -v -E '^[0-9a-f]+ [^ ]+@scarecrow\.invalid [^ ]+@scarecrow\.invalid \+0000 \+0000$' || true)
    if [ -n "$bad" ]; then
        echo "Commits without the project alias or a UTC timestamp:"
        echo "$bad"
        status=1
    fi
fi

ci/scan-history.sh || status=1

[ "$status" -eq 0 ] && echo "ok"
exit "$status"
