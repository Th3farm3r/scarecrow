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
cp ci/check-anonymity.sh ci/scan-history.sh "$base/ci/"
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

cd "$here"
[ "$status" -eq 0 ] && echo "the anonymity check finds every case"
exit "$status"
