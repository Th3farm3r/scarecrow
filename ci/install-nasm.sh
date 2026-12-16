#!/bin/sh
# Installs NASM on a Windows machine of GitHub Actions, at a fixed version and
# checked against its SHA-256. AWS-LC builds its Windows assembly with it.
set -eu
version=2.16.03
sha256=3ee4782247bcb874378d02f7eab4e294a84d3d15f3f6ee2de2f47a46aa7226e6
to=$(cygpath --unix "$RUNNER_TEMP")/nasm
mkdir -p "$to"
curl --fail --silent --show-error --location --retry 5 --output "$to/nasm.zip" \
    "https://www.nasm.us/pub/nasm/releasebuilds/$version/win64/nasm-$version-win64.zip"
echo "$sha256  $to/nasm.zip" | sha256sum --check --quiet
# Windows' own tar reads zip files. The one in Git's shell does not.
/c/Windows/System32/tar.exe -xf "$(cygpath --windows "$to/nasm.zip")" -C "$(cygpath --windows "$to")"
"$to/nasm-$version/nasm" --version
cygpath --windows "$to/nasm-$version" >> "$GITHUB_PATH"
