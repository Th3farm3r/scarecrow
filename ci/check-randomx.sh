#!/bin/sh
# Checks the RandomX library the node is built on.
#
# 1. The source is the pinned commit of RandomX, unchanged.
# 2. Built unchanged, it passes every one of its own reference tests.
# 3. Built with the Scarecrow salt and nothing else changed, it still passes
#    every reference test that is not tied to the upstream salt.
# 4. That build reproduces the committed vectors, through a C++ program that
#    shares no code with the Rust binding.
# 5. The node's self-test passes on the real build and fails on a build with a
#    wrong salt.
#
# Run with REGENERATE=1 to rewrite the committed vectors instead of comparing.
set -eu
cd "$(dirname "$0")/.."

pinned=d59ab5814c99799dd9505cb317cbbb9062c11fde
source_dir=crates/sc-pow/vendor/RandomX
vectors=crates/sc-pow/tests/vectors
work=target/randomx-check
upstream_line='#define RANDOMX_ARGON_SALT         "RandomX\x03"'
scarecrow_line='#define RANDOMX_ARGON_SALT         "ScarecrowTestRX"'

# --- 1. The pinned source, unchanged ----------------------------------------------
actual=$(git -C "$source_dir" rev-parse HEAD)
if [ "$actual" != "$pinned" ]; then
    echo "RandomX is at commit $actual, expected $pinned" >&2
    exit 1
fi
if [ -n "$(git -C "$source_dir" status --porcelain)" ]; then
    echo "The RandomX source has local changes:" >&2
    git -C "$source_dir" status --short >&2
    exit 1
fi
echo "RandomX source is commit $pinned, unchanged."

rm -rf "$work"
mkdir -p "$work"

build() { # source directory, build directory
    cmake -S "$1" -B "$2" -DCMAKE_BUILD_TYPE=Release -DARCH=default >"$2.configure.log" 2>&1 \
        || { cat "$2.configure.log" >&2; exit 1; }
    cmake --build "$2" --parallel >"$2.build.log" 2>&1 \
        || { tail -n 40 "$2.build.log" >&2; exit 1; }
}

# --- 2. Upstream, unchanged ----------------------------------------------------------
build "$source_dir" "$work/upstream"
"$work/upstream/randomx-tests" >"$work/upstream.tests.log" 2>&1 \
    || { tail -n 40 "$work/upstream.tests.log" >&2; echo "Upstream salt: reference tests failed" >&2; exit 1; }
passed=$(grep -c -E '^\[ *[0-9]+\].*PASSED$' "$work/upstream.tests.log" || true)
skipped=$(grep -c 'SKIPPED$' "$work/upstream.tests.log" || true)
if ! grep -q '^All tests PASSED$' "$work/upstream.tests.log" || [ "$passed" -ne 110 ] || [ "$skipped" -ne 1 ]; then
    tail -n 40 "$work/upstream.tests.log" >&2
    echo "Upstream salt: expected 110 reference tests to pass and 1 to be skipped" >&2
    exit 1
fi
echo "Upstream salt: 110 reference tests passed, 1 skipped, which needs a CPU without AES."

# --- 3. The Scarecrow salt, nothing else changed --------------------------------------
mkdir -p "$work/patched-source"
cp "$source_dir/CMakeLists.txt" "$work/patched-source/"
cp -R "$source_dir/src" "$work/patched-source/src"
config="$work/patched-source/src/configuration.h"
if [ "$(grep -c -F "$upstream_line" "$config")" -ne 1 ]; then
    echo "The upstream salt line was not found exactly once." >&2
    exit 1
fi
sed -i 's/^#define RANDOMX_ARGON_SALT         "RandomX\\x03"$/#define RANDOMX_ARGON_SALT         "ScarecrowTestRX"/' "$config"
changed=$(diff "$source_dir/src/configuration.h" "$config" | grep -c '^[<>]' || true)
if [ "$changed" -ne 2 ] || [ "$(grep -c -F "$scarecrow_line" "$config")" -ne 1 ]; then
    echo "The salt patch did not change exactly one line." >&2
    exit 1
fi
if ! diff -r -q -x configuration.h "$source_dir/src" "$work/patched-source/src" >/dev/null; then
    echo "The patched source differs from upstream in more than the salt." >&2
    exit 1
fi
build "$work/patched-source" "$work/patched"

# With any salt but its own, the upstream test program stops at test 106,
# "Preserve rounding mode". That test compares a hash with the upstream-salt
# answer but, unlike the other hash tests, is not skipped when the salt
# differs. So the expected result here is exact: tests 1 to 105 each pass or
# are skipped, and the program then aborts on that one comparison. The
# generator below checks the rounding mode itself.
"$work/patched/randomx-tests" >"$work/patched.tests.log" 2>&1 || true
passed=$(grep -c -E '^\[ *[0-9]+\].*PASSED$' "$work/patched.tests.log" || true)
skipped=$(grep -c 'SKIPPED$' "$work/patched.tests.log" || true)
other=$(grep -E '^\[ *[0-9]+\]' "$work/patched.tests.log" | grep -v -E '(PASSED|SKIPPED)$' || true)
expected_stop='[106] Preserve rounding mode'
expected_assert='equalsHex(hash, "300a0adb47603dedb42228ccb2b211104f4da45af709cd7547cd049e9489c969")'
if [ "$passed" -ne 77 ] || [ "$skipped" -ne 28 ] \
    || [ "$(printf '%s\n' "$other" | grep -c .)" -ne 1 ] \
    || ! printf '%s\n' "$other" | grep -q -F "$expected_stop" \
    || ! printf '%s\n' "$other" | grep -q -F "$expected_assert"; then
    tail -n 40 "$work/patched.tests.log" >&2
    echo "Scarecrow salt: the reference tests did not end as expected" >&2
    exit 1
fi
echo "Scarecrow salt: 77 reference tests passed, 28 skipped as tied to the upstream salt."
echo "  The upstream program then stops at test 106, which lacks the salt guard. See DECISIONS.md."

# --- 4. The committed vectors -----------------------------------------------------------
c++ -std=c++11 -O2 -I "$source_dir/src" "$vectors/randomx_vectors.cpp" \
    "$work/patched/librandomx.a" -lpthread -Wl,-z,noexecstack -o "$work/randomx_vectors"
"$work/randomx_vectors" >"$work/randomx_scarecrow.txt"
if [ "${REGENERATE:-0}" = 1 ]; then
    cp "$work/randomx_scarecrow.txt" "$vectors/randomx_scarecrow.txt"
    echo "Vectors rewritten."
elif ! cmp -s "$work/randomx_scarecrow.txt" "$vectors/randomx_scarecrow.txt"; then
    echo "The committed RandomX vectors do not match the library:" >&2
    diff "$vectors/randomx_scarecrow.txt" "$work/randomx_scarecrow.txt" >&2 || true
    exit 1
else
    echo "The C++ generator reproduces all $(wc -l <"$vectors/randomx_scarecrow.txt" | tr -d ' ') committed vectors."
fi

# The same for version 2.
"$work/randomx_vectors" v2 >"$work/randomx_scarecrow_v2.txt"
if ! cmp -s "$work/randomx_scarecrow_v2.txt" "$vectors/randomx_scarecrow_v2.txt"; then
    echo "The committed vectors of version 2 do not match the library." >&2
    exit 1
fi
echo "The C++ generator reproduces the vectors of version 2."

# --- 5. The self-test, on the real build and on a wrong one -----------------------------
if ! cargo run --locked --quiet --package sc-pow --example self_test >"$work/self_test.log" 2>&1; then
    cat "$work/self_test.log" >&2
    echo "The self-test failed on the real build." >&2
    exit 1
fi
echo "Self-test passes on the real build."

if SC_POW_WRONG_SALT_FOR_SELF_TEST=1 cargo run --locked --quiet --package sc-pow \
    --example self_test --target-dir "$work/wrong-salt-target" >"$work/self_test_wrong.log" 2>&1; then
    cat "$work/self_test_wrong.log" >&2
    echo "The self-test passed on a build with the wrong salt." >&2
    exit 1
fi
if ! grep -q 'RandomX self-test failed: this build computes the wrong hash' "$work/self_test_wrong.log"; then
    cat "$work/self_test_wrong.log" >&2
    echo "The wrong-salt build failed, but not with the self-test's message." >&2
    exit 1
fi
echo "Self-test fails on a build with the wrong salt."
