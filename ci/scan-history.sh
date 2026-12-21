#!/bin/sh
# Searches every commit on every branch, with its message and its author, and
# every tag, with its message and its tagger, for
# what must never be published: home directory paths, email addresses, IP
# addresses of real machines, and trailers that name an author or a tool.
#
#   ci/scan-history.sh [file]
#
# The file, kept outside the repository, names private words to search for
# too, one a line: real names, user names, host names, addresses, domains.
# What is found is printed without the word itself.
set -eu
private=${1:+$(realpath "$1")}
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git log --all --format='commit %h%n%an <%ae>%n%cn <%ce>%n%B' -p --text >"$work/history"
# The tags' taggers and messages too (Q164).
git for-each-ref refs/tags --format='tag %(refname:short)%0a%(taggername) <%(taggeremail:trim)>%0a%(contents)' >>"$work/history"
status=0

report() {
    [ -s "$work/found" ] || return 0
    echo "$1:"
    sort "$work/found" | uniq -c
    status=1
}


LC_ALL=C grep -aoE '/(home|Users)/[A-Za-z0-9][A-Za-z0-9._-]*' "$work/history" \
    >"$work/found" || true
report "Home directory paths"

LC_ALL=C grep -aoE '[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}' "$work/history" \
    | grep -vxE 'farmer@scarecrow\.invalid|thefarm3r@proton\.me|journald@scarecrow\.conf' >"$work/found" || true
report "Email addresses"

# Version numbers and 0.0.0.0, loopback and documentation addresses, and the public seeds.
LC_ALL=C grep -aoE '(^|[^0-9.])([0-9]{1,3}\.){3}[0-9]{1,3}($|[^0-9.])' "$work/history" \
    | grep -oE '([0-9]{1,3}\.){3}[0-9]{1,3}' \
    | grep -vE '^(127\.|0\.|192\.0\.2\.|198\.51\.100\.|203\.0\.113\.)' \
    | grep -vxE '51\.222\.73\.158|107\.175\.213\.57' >"$work/found" || true
report "IP addresses"

# IPv6 addresses of machines: not loopback, nor the documentation ranges (Q166).
LC_ALL=C grep -aoE '([0-9A-Fa-f]{1,4}:){1,7}:?([0-9A-Fa-f]{1,4}:?){0,7}' "$work/history" \
    | python3 -I ci/anonymity.py ipv6 >"$work/found" || true
report "IPv6 addresses"

# Pictures with metadata, in every commit (Q166).
if ! python3 -I ci/anonymity.py pictures --history >"$work/pictures"; then
    echo "Pictures with metadata:"
    cat "$work/pictures"
    status=1
fi

LC_ALL=C grep -aiE '^ *(co-authored-by|signed-off-by|[a-z]+-session):' "$work/history" \
    >"$work/found" || true
report "Trailers"

if [ -n "$private" ]; then
    count=0
    while IFS= read -r word; do
        [ -n "$word" ] || continue
        count=$((count + 1))
        hits=$(LC_ALL=C grep -aicwF -e "$word" "$work/history" || true)
        if [ "$hits" -ne 0 ]; then
            echo "Private word on line $count of the list: $hits lines"
            status=1
        fi
    done <"$private"
    echo "$count private words searched for"
fi

[ "$status" -eq 0 ] && echo "ok: $(git rev-list --all --count) commits"
exit "$status"
