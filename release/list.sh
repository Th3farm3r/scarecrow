#!/bin/sh
# Makes SHA256SUMS, the one list that the Farmer signs, for every file of a
# release: the Linux archive, the Windows archive, and any other file in the
# folder. The lists that the builds wrote must agree first: SHA256SUMS from
# release/build.sh and SHA256SUMS-windows from release/build-windows.sh. Then
# release/check-list.sh checks the folder as a user meets it. See Q162.
#
#   release/list.sh <folder with the files of both builds>
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$1"
lists=$(ls | grep -E '^([A-Z]+-)?SHA256SUMS(-[a-z]+)?$')
sha256sum --check $lists
rm $lists
files=$(ls)
sha256sum $files >SHA256SUMS
"$here/check-list.sh" .
cat SHA256SUMS
