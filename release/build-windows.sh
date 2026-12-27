#!/bin/sh
# Builds the Windows release files of the current commit. GitHub Actions runs
# it on a Windows runner. It also runs in Git Bash on a Windows machine with
# rustup, Python 3, NASM and the C++ tools of Visual Studio.
#
#   release/build-windows.sh [output directory, default: target/release-files]
#
# Only committed files go in. It builds in C:\scarecrow-build, which must not
# exist. What could make two builds differ is fixed as in
# release/build-inside.sh: the time, the paths, and the Rust toolchain. The
# version of Visual Studio cannot be fixed, so the build names it: the same
# version gives the same bytes. See Q129.
set -eu
cd "$(dirname "$0")/.."
repository=$(pwd)
mkdir -p "${1:-target/release-files}"
out=$(cd "${1:-target/release-files}" && pwd)
if [ -n "$(git status --porcelain)" ]; then
    echo "there are changes that are not committed; the build uses commits only" >&2
    exit 1
fi
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
export SOURCE_DATE_EPOCH LC_ALL=C TZ=UTC

# One folder on every machine, as in the container of the Linux build: the
# compilers write parts of it into the binaries, and it names no one.
root=/c/scarecrow-build
mkdir "$root" || {
    echo "remove $root, or wait for the build that uses it" >&2
    exit 1
}
trap 'rm -rf "$root"' EXIT
release/export-source.sh "$root/source"
windows() { cygpath --windows "$1"; }
source=$(windows "$root/source")
CARGO_HOME=$(windows "$root/cargo")
CARGO_TARGET_DIR=$(windows "$root/target")
export CARGO_HOME CARGO_TARGET_DIR CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_STRIP=symbols

# Both linkers' time stamps become hashes of what is linked, and the compilers
# write no local path. These flags replace those of .cargo/config.toml.
RUSTFLAGS="-Ctarget-feature=+crt-static -Clink-arg=/Brepro"
RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$source=scarecrow"
RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$CARGO_HOME=cargo"
RUSTFLAGS="$RUSTFLAGS --remap-path-prefix=$CARGO_TARGET_DIR=target"
CFLAGS="-Brepro -experimental:deterministic"
CFLAGS="$CFLAGS -pathmap:$source=scarecrow -pathmap:$CARGO_HOME=cargo -pathmap:$CARGO_TARGET_DIR=target"
export RUSTFLAGS CFLAGS CXXFLAGS="$CFLAGS"
# Git Bash would turn the options that begin with a slash into paths.
export MSYS2_ARG_CONV_EXCL='*'

target=x86_64-pc-windows-msvc
cd "$root/source"
if [ "${WAY:-}" = names ]; then
    fsutil 8dot3name query C: || true
    fsutil 8dot3name set C: 1
fi
cargo fetch --locked --target $target
# Trial: WAY is names (no short names on the volume) or map (the short form is
# mapped too). SWAP makes the folders again in the order that gave other bytes.
crates=$(echo "$root"/cargo/registry/src/*)
if [ "${SWAP:-0}" = 1 ]; then
    mv "$crates"/aws-lc-rs-* "$root/held-rs"; mv "$crates"/aws-lc-sys-* "$root/held-sys"
    rs=aws-lc-rs-1.20.0; sys=aws-lc-sys-0.48.0
    mv "$root/held-sys" "$crates/$sys"; mv "$root/held-rs" "$crates/$rs"
fi
short=$(cygpath --dos "$crates"/aws-lc-sys-*)
echo "TRIAL short name $short"
if [ "${WAY:-}" = map ]; then
    long=$(basename "$crates"/aws-lc-sys-*)
    CFLAGS="$CFLAGS -pathmap:$short=cargo\\registry\\src\\$(basename "$crates")\\$long"
    export CFLAGS CXXFLAGS="$CFLAGS"
    echo "TRIAL flags $CFLAGS"
fi
cargo build --frozen --release --target $target --package sc-node --package sc-wallet --package sc-release --bins
# Trial only: the checksums of every part, and the parts themselves if a
# program differs from the known ones.
(cd "$root/target" && find . -type f \( -name '*.rlib' -o -name '*.lib' -o -name '*.obj' -o -name '*.o' -o -name '*.exe' -o -name '*.dll' -o -name '*.rmeta' \) -print0 | sort -z | xargs -0 sha256sum) >"$out/parts.txt"
(cd "$root/target/$target/release" && sha256sum scarecrowd.exe scarecrow-cli.exe scarecrow-release.exe | sed "s/^/TRIAL /")
python -I "$repository/measure/paths.py" "$(windows "$root/target/$target/release")"
# Named in the log, because another version may give other bytes.
cmake --version | head -n 1
nasm --version
"$(cygpath --unix "$PROGRAMFILES (x86)")/Microsoft Visual Studio/Installer/vswhere.exe" \
    -latest -products '*' -property catalog_productDisplayVersion

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
name=scarecrow-$version-windows-x86_64
files=$root/files/$name
mkdir -p "$files"
for binary in scarecrowd scarecrow-cli scarecrow-release; do
    cp "$root/target/$target/release/$binary.exe" "$files/"
done
cp README.md LICENSE-MIT LICENSE-APACHE "$files/"
python -I release/third-party-licences.py $target sc-node sc-wallet sc-release > "$files/THIRD-PARTY-LICENCES.txt"
python -I release/zip.py "$(windows "$root/files")" "$(windows "$out/$name.zip")" "$SOURCE_DATE_EPOCH"

cd "$repository"
unset MSYS2_ARG_CONV_EXCL
release/check-paths.sh "$out/$name.zip"
cd "$out"
sha256sum "$name.zip" | sed 's/ \*/  /' > SHA256SUMS-windows
echo "commit $(git -C "$repository" rev-parse HEAD)"
cat SHA256SUMS-windows
