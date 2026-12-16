#!/bin/sh
# Builds the release files inside the container that release/build.sh starts.
# The source is in $BUILD_ROOT/source and the files go to $BUILD_ROOT/out.
#
# What could make two builds differ is fixed here: the tools' versions, the
# time (SOURCE_DATE_EPOCH, the commit's), the locale, and the paths, which are
# replaced in everything the compilers write.
set -eu
root=${BUILD_ROOT:-/build}
source=$root/source
: "${SOURCE_DATE_EPOCH:?the time of the release commit}"
export SOURCE_DATE_EPOCH LC_ALL=C TZ=UTC
umask 022

cmake_version=4.5.1
cmake_sha256=83b71181fb62b4fe8f26067a9321448572e7a43bd04ff6c7f54a24c33698f16d
toolchain=$(sed -n 's/^channel = "\(.*\)"$/\1/p' "$source/rust-toolchain.toml")

# The toolchain file also asks for parts that a release does not need. Naming
# the toolchain uses the one in the image, and fetches nothing.
export RUSTUP_TOOLCHAIN="$toolchain"
rustc --version | grep -q "^rustc $toolchain " || {
    echo "the image does not hold Rust $toolchain" >&2
    exit 1
}

mkdir -p "$root/tools"
cmake=cmake-$cmake_version-linux-x86_64
curl --fail --silent --show-error --location --output "$root/tools/cmake.tar.gz" \
    "https://github.com/Kitware/CMake/releases/download/v$cmake_version/$cmake.tar.gz"
echo "$cmake_sha256  $root/tools/cmake.tar.gz" | sha256sum --check --quiet
tar -xzf "$root/tools/cmake.tar.gz" -C "$root/tools"
export PATH="$root/tools/$cmake/bin:$PATH"

export CARGO_HOME="$root/cargo" CARGO_TARGET_DIR="$root/target"
c_paths="-ffile-prefix-map=$source=scarecrow -ffile-prefix-map=$root/cargo=cargo -ffile-prefix-map=$root/target=target"
export CFLAGS="$c_paths" CXXFLAGS="$c_paths"
export RUSTFLAGS="--remap-path-prefix=$source=scarecrow --remap-path-prefix=$root/cargo=cargo --remap-path-prefix=$root/target=target"
export CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_INCREMENTAL=0

cd "$source"
cargo fetch --locked --target x86_64-unknown-linux-gnu
cargo build --frozen --release --target x86_64-unknown-linux-gnu \
    --package sc-node --package sc-wallet --package sc-release --bins

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
name=scarecrow-$version-linux-x86_64
files=$root/files/$name
mkdir -p "$files" "$root/out"
for binary in scarecrowd scarecrow-cli scarecrow-release; do
    cp "$root/target/x86_64-unknown-linux-gnu/release/$binary" "$files/"
done
cp README.md LICENSE-MIT LICENSE-APACHE "$files/"
python3 -I release/third-party-licences.py x86_64-unknown-linux-gnu \
    sc-node sc-wallet sc-release > "$files/THIRD-PARTY-LICENCES.txt"

tar --create --sort=name --format=gnu --mtime="@$SOURCE_DATE_EPOCH" \
    --owner=0 --group=0 --numeric-owner --mode=u=rwX,go=rX \
    --directory="$root/files" "$name" | gzip --no-name --best > "$root/out/$name.tar.gz"
cd "$root/out"
sha256sum "$name.tar.gz" > SHA256SUMS
