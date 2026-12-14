#!/bin/sh
# Fails if the stand-in for RandomX could reach a library or a binary.
#
# testing/fake_pow.rs belongs to no crate. Test code includes it by path.
# This script checks that only files in a `tests` directory name it, and
# that no file outside test code implements the `ProofOfWork` trait, other
# than the real verifier in sc-pow.
set -eu
cd "$(dirname "$0")/.."

status=0

# Every file that names the stand-in or its directory.
hits=$(grep -rnE 'fake_pow|testing/' crates --include='*.rs' --include='*.toml' \
    | grep -v '^crates/sc-pow/vendor/' \
    | grep -v -E '^crates/[^/]+/tests/' || true)
if [ -n "$hits" ]; then
    echo "the stand-in for RandomX is named outside a tests directory:"
    echo "$hits"
    status=1
fi

# The trait has one implementation outside test code.
hits=$(grep -rnE 'impl[[:space:]]+(sc_pow::)?ProofOfWork[[:space:]]+for' crates --include='*.rs' \
    | grep -v '^crates/sc-pow/vendor/' \
    | grep -v -E '^crates/[^/]+/tests/' \
    | grep -v '^crates/sc-pow/src/verifier.rs:.*for Verifier' || true)
if [ -n "$hits" ]; then
    echo "ProofOfWork is implemented outside sc-pow's verifier and test code:"
    echo "$hits"
    status=1
fi

# No crate lists the directory as a source or a dependency.
if grep -rn 'testing' Cargo.toml crates/*/Cargo.toml | grep -q .; then
    echo "a Cargo.toml names the testing directory"
    status=1
fi

# The stand-in itself exists where the tests expect it.
if [ ! -f testing/fake_pow.rs ]; then
    echo "testing/fake_pow.rs is missing"
    status=1
fi

if [ "$status" -eq 0 ]; then
    echo "ok: the stand-in for RandomX is used by test code only"
fi
exit "$status"
