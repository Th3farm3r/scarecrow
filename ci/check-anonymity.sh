#!/bin/sh
# Fails if tracked files hold home directory paths, or email addresses other
# than the security contact, or if a commit or a tag does not carry the
# project alias, its name and email, and a UTC timestamp, or is signed. Then
# searches the history for the same.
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

emails=$(git grep -nI -P '[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}' -- . ":!$self" ':!ci/scan-history.sh' ':!Cargo.lock' \
    | grep -vE 'thefarm3r@proton\.me|journald@scarecrow\.conf' || true)
if [ -n "$emails" ]; then
    echo "Email addresses in tracked files:"
    echo "$emails"
    status=1
fi

# Commits: the alias's name and email, as author and committer, at UTC (Q164).
alias='Farmer\|farmer@scarecrow\.invalid'
if git rev-parse --verify -q HEAD >/dev/null; then
    bad=$(git log --all --format='%h|%an|%ae|%cn|%ce|%ad|%cd' --date=format:'%z' \
        | grep -v -E "^[0-9a-f]+\|$alias\|$alias\|\+0000\|\+0000\$" || true)
    if [ -n "$bad" ]; then
        echo "Commits without the project alias or a UTC timestamp:"
        echo "$bad"
        status=1
    fi
    # A signature names its key, and the key its account. Git cannot check an
    # SSH signature without a list of signers, and then says there is none, so
    # this looks for the signature itself.
    signed=$(git log --all --format=raw | grep -c -E '^gpgsig(-sha256)? ' || true)
    if [ "$signed" -ne 0 ]; then
        echo "Signed commits: $signed"
        git log --all --format='%h %s' --no-show-signature \
            | while read -r commit rest; do
                git cat-file commit "$commit" | sed '/^$/q' | grep -q -E '^gpgsig(-sha256)? ' && echo "$commit $rest"
            done
        status=1
    fi
fi

# Tags: the alias as tagger, at UTC, without a signature. A tag without a
# message has no tagger and is fine.
bad=$(git for-each-ref refs/tags --format='%(objecttype)|%(refname:short)|%(taggername)|%(taggeremail:trim)|%(taggerdate:format:%z)' \
    | grep '^tag|' | grep -v -E "^tag\|[^|]+\|$alias\|\+0000\$" || true)
if [ -n "$bad" ]; then
    echo "Tags without the project alias or a UTC timestamp:"
    echo "$bad"
    status=1
fi
for tag in $(git for-each-ref refs/tags --format='%(objecttype) %(refname:short)' | sed -n 's/^tag //p'); do
    if [ -n "$(git for-each-ref "refs/tags/$tag" --format='%(contents:signature)')" ]; then
        echo "Signed tag: $tag"
        status=1
    fi
done

# Pictures with metadata: a place, a camera's serial, an author (Q166).
python3 -I ci/anonymity.py pictures >/dev/null || {
    echo "Pictures with metadata:"
    python3 -I ci/anonymity.py pictures
    status=1
}

ci/scan-history.sh || status=1

[ "$status" -eq 0 ] && echo "ok"
exit "$status"
