#!/bin/sh
# Tries ci/check-anonymity.sh on small repositories, each with one thing that
# must not be published, and on some that are fine (Q164).
set -eu
cd "$(dirname "$0")/.."
here=$PWD
status=0

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Nothing of this machine's git settings comes in.
export HOME="$work/home" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
mkdir -p "$HOME"
ssh-keygen -q -t ed25519 -N "" -C "" -f "$work/key"
unset GIT_AUTHOR_NAME GIT_AUTHOR_EMAIL GIT_COMMITTER_NAME GIT_COMMITTER_EMAIL \
    GIT_AUTHOR_DATE GIT_COMMITTER_DATE

by() { # by <author> <author's email> <committer> <committer's email> <zone> git …
    an=$1 ae=$2 cn=$3 ce=$4 zone=$5
    shift 5
    GIT_AUTHOR_NAME=$an GIT_AUTHOR_EMAIL=$ae GIT_COMMITTER_NAME=$cn GIT_COMMITTER_EMAIL=$ce \
        GIT_AUTHOR_DATE="2026-12-21T12:00:00$zone" GIT_COMMITTER_DATE="2026-12-21T12:00:00$zone" "$@"
}
# The emails are put together here, so that the anonymity check finds none
# in this file.
at=@
F=farmer${at}scarecrow.invalid someone=someone${at}scarecrow.invalid elsewhere=someone${at}example.org
farmer() { by Farmer $F Farmer $F +00:00 "$@"; }
signing="-c gpg.format=ssh -c user.signingkey=$work/key"

base=$work/base
git init -q "$base"
mkdir "$base/ci"
cp ci/check-anonymity.sh ci/scan-history.sh ci/anonymity.py "$base/ci/"
(cd "$base" && git add ci && farmer git commit -q -m "The checks")

# case <name> pass|fail <commands run in a copy of the base>
case_() {
    name=$1 expected=$2 commands=$3
    copy=$work/$name
    git clone -q "$base" "$copy"
    (cd "$copy" && eval "$commands")
    if (cd "$copy" && sh ci/check-anonymity.sh) >"$copy.out" 2>&1; then got=pass; else got=fail; fi
    if [ "$got" != "$expected" ]; then
        echo "check-anonymity.sh, $name: expected $expected, got $got"
        sed 's/^/    /' "$copy.out"
        status=1
    fi
}
one() { echo "$1" >"$1" && git add "$1"; }
# picture <file> clean|author|exif: a PNG of one pixel, or a JPEG with EXIF.
picture() {
    python3 -I -c 'import struct, sys, zlib
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
name, kind = sys.argv[1:3]
if kind == "exif":
    exif = b"Exif\0\0MM\0*\0\0\0\x08\0\0"
    data = b"\xff\xd8\xff\xe1" + struct.pack(">H", len(exif) + 2) + exif + b"\xff\xd9"
else:
    extra = [chunk(b"tEXt", b"Author\0Someone")] if kind == "author" else []
    head = chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 0, 0, 0, 0))
    body = chunk(b"IDAT", zlib.compress(b"\0\0")) + chunk(b"IEND", b"")
    data = b"\x89PNG\r\n\x1a\n" + head + b"".join(extra) + body
open(name, "wb").write(data)' "$1" "$2"
    git add "$1"
}
# The addresses are put together here, so that the scan finds none in this file.
machine_v6=$(printf '%s:%s::%s' 2a01 4f8 1)
documentation_v6=$(printf '%s:%s::%s' 2001 db8 1)

case_ alias pass 'one a; farmer git commit -q -m a'
case_ author-name fail 'one a; by "Real Name" $F Farmer $F +00:00 git commit -q -m a'
case_ committer-name fail 'one a; by Farmer $F "Real Name" $F +00:00 git commit -q -m a'
case_ committer-email fail 'one a; by Farmer $F Farmer $someone +00:00 git commit -q -m a'
case_ zone fail 'one a; by Farmer $F Farmer $F +02:00 git commit -q -m a'
case_ signed-commit fail "one a; farmer git $signing commit -q -S -m a"
case_ on-another-branch fail 'git checkout -q -b other; one a; by "Real Name" $F Farmer $F +00:00 git commit -q -m a; git checkout -q -'
case_ light-tag pass 'git tag v1'
case_ alias-tag pass 'farmer git tag -m v1 v1'
case_ tagger-name fail 'by Farmer $F "Real Name" $F +00:00 git tag -m v1 v1'
case_ tagger-email fail 'by Farmer $F Farmer $someone +00:00 git tag -m v1 v1'
case_ tagger-zone fail 'by Farmer $F Farmer $F -05:00 git tag -m v1 v1'
case_ signed-tag fail "farmer git $signing tag -s -m v1 v1"
case_ tag-message fail 'farmer git tag -m "by $elsewhere" v1'
case_ clean-picture pass 'picture a.png clean; farmer git commit -q -m a'
case_ picture-author fail 'picture a.png author; farmer git commit -q -m a'
case_ picture-exif fail 'picture a.jpg exif; farmer git commit -q -m a'
case_ picture-gone-but-in-history fail 'picture a.png author; farmer git commit -q -m a; git rm -q a.png; farmer git commit -q -m b'
case_ machine-ipv6 fail 'echo "seed at $machine_v6" >a; git add a; farmer git commit -q -m a'
case_ documentation-ipv6 pass 'echo "seed at $documentation_v6 and ::1" >a; git add a; farmer git commit -q -m a'

cd "$here"
[ "$status" -eq 0 ] && echo "the anonymity check finds every case"
exit "$status"
