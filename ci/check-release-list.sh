#!/bin/sh
# release/list.sh and release/check-list.sh, on small made-up release files:
# a release whose every file is in the signed list, with scarecrow-release in
# both archives, passes; each way of missing that fails.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# make <folder> <programs in the Windows archive>
make() {
    rm -rf "${work:?}/$1" "$work/files"
    mkdir -p "$work/$1" "$work/files/scarecrow-9.9.9-linux-x86_64" "$work/files/scarecrow-9.9.9-windows-x86_64"
    for program in scarecrowd scarecrow-cli scarecrow-release; do
        echo "$program" >"$work/files/scarecrow-9.9.9-linux-x86_64/$program"
    done
    for program in $2; do
        echo "$program" >"$work/files/scarecrow-9.9.9-windows-x86_64/$program.exe"
    done
    tar -czf "$work/$1/scarecrow-9.9.9-linux-x86_64.tar.gz" -C "$work/files" scarecrow-9.9.9-linux-x86_64
    (cd "$work/files" && python3 -I -m zipfile -c "$work/$1/scarecrow-9.9.9-windows-x86_64.zip" scarecrow-9.9.9-windows-x86_64)
    (cd "$work/$1" && sha256sum scarecrow-9.9.9-linux-x86_64.tar.gz >SHA256SUMS &&
        sha256sum scarecrow-9.9.9-windows-x86_64.zip >SHA256SUMS-windows)
}
# fails <folder> <command> <what it must say>
fails() {
    if "$here/release/$2" "$work/$1" >"$work/said" 2>&1; then
        echo "release/$2 passed on $1" >&2
        exit 1
    fi
    grep -q "$3" "$work/said" || {
        cat "$work/said" >&2
        exit 1
    }
}

make good "scarecrowd scarecrow-cli scarecrow-release"
"$here/release/list.sh" "$work/good" >"$work/said"
[ "$(ls "$work/good")" = "SHA256SUMS
scarecrow-9.9.9-linux-x86_64.tar.gz
scarecrow-9.9.9-windows-x86_64.zip" ]
[ "$(wc -l <"$work/good/SHA256SUMS")" -eq 2 ]
grep -q '  scarecrow-9.9.9-windows-x86_64.zip$' "$work/good/SHA256SUMS"
echo "a release with both archives in one list passes"

make no-tool "scarecrowd scarecrow-cli"
fails no-tool list.sh "scarecrow-release.exe is not in scarecrow-9.9.9-windows-x86_64.zip"
echo "a Windows archive without scarecrow-release.exe fails"

# As rc.4's files were: the Windows archive kept beside a list without it.
make apart "scarecrowd scarecrow-cli scarecrow-release"
rm "$work/apart/SHA256SUMS-windows"
fails apart check-list.sh "scarecrow-9.9.9-windows-x86_64.zip is not in SHA256SUMS"
echo "a file that is not in the signed list fails"

make changed "scarecrowd scarecrow-cli scarecrow-release"
echo more >>"$work/changed/scarecrow-9.9.9-windows-x86_64.zip"
fails changed list.sh "FAILED"
echo "an archive that differs from its build's list fails"

make linux-only "scarecrowd scarecrow-cli scarecrow-release"
rm "$work/linux-only/scarecrow-9.9.9-windows-x86_64.zip" "$work/linux-only/SHA256SUMS-windows"
fails linux-only list.sh "there is no Windows archive"
echo "a release without its Windows archive fails"
