#!/bin/sh
# Fails if a binary in a release archive holds a path of the machine that
# built it, or the name of its user or host.
set -eu
cd "$(dirname "$0")/.."
archive=$1
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
case "$archive" in
    *.zip) python -I -m zipfile -e "$archive" "$work" ;;
    *) tar -xzf "$archive" -C "$work" ;;
esac

status=0
for binary in "$work"/*/scarecrow*; do
    found=$(LC_ALL=C grep -aoE \
        '/(home|Users|root|build|tmp|opt|mnt|srv|github|workspace|usr/local|usr/src|var/lib)/[!-~]*|\.cargo/registry|\.rustup/|[A-Za-z]:[\\/]+(Users|a|Windows|Program Files)[\\/][ -~]*' \
        "$binary" | sort -u || true)
    for word in "$(id -un)" "$(uname -n)" "$(hostname -f 2>/dev/null || true)"; do
        # A name that is also a word of the source, such as "server" or the
        # project's own name, says nothing about the machine.
        [ -n "$word" ] || continue
        if git grep -qiwF -e "$word"; then continue; fi
        if LC_ALL=C grep -aqwF -e "$word" "$binary"; then
            found="$found
the name of this machine or of its user"
        fi
    done
    if [ -n "$found" ]; then
        echo "${binary##*/} holds:"
        echo "$found"
        status=1
    fi
done
[ "$status" -eq 0 ] && echo "no local paths in the binaries"
exit "$status"
