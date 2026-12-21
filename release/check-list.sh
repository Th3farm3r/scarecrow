#!/bin/sh
# Checks a release folder as a user meets it on the release page: every file
# that can be downloaded is in SHA256SUMS, the list that the Farmer signs, with
# its right checksum; there are a Linux and a Windows archive; and each holds
# scarecrow-release, which checks that signature. See Q162.
#
#   release/check-list.sh <folder>
set -eu
cd "$1"
failed=0
fail() {
    echo "$*" >&2
    failed=1
}
[ -f SHA256SUMS ] || {
    echo "there is no SHA256SUMS" >&2
    exit 1
}
for file in *; do
    case $file in SHA256SUMS | SHA256SUMS.sig) continue ;; esac
    awk -v file="$file" '$2 == file { found = 1 } END { exit !found }' SHA256SUMS ||
        fail "$file is not in SHA256SUMS, the list that is signed"
done
sha256sum --check --quiet SHA256SUMS || failed=1

found=
for archive in *-linux-x86_64.tar.gz; do
    [ -f "$archive" ] || continue
    found=linux
    tar -tzf "$archive" | grep -q '^[^/]*/scarecrow-release$' ||
        fail "scarecrow-release is not in $archive"
done
[ -n "$found" ] || fail "there is no Linux archive"
found=
for archive in *-windows-x86_64.zip; do
    [ -f "$archive" ] || continue
    found=windows
    python3 -I -c 'import sys, zipfile; print("\n".join(zipfile.ZipFile(sys.argv[1]).namelist()))' "$archive" |
        grep -q '^[^/]*/scarecrow-release\.exe$' ||
        fail "scarecrow-release.exe is not in $archive: on Windows nobody could check the signature"
done
[ -n "$found" ] || fail "there is no Windows archive"
exit $failed
