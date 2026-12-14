#!/bin/sh
# Runs every check that CI runs. Any CI service can call this one script.
set -eu
cd "$(dirname "$0")/.."

step() { printf '\n== %s\n' "$1"; }

step "Formatting"
cargo fmt --all -- --check

step "Lints"
cargo clippy --workspace --all-targets --locked -- -D warnings

step "Tests"
cargo test --workspace --locked

step "unsafe appears only in the RandomX binding"
ci/check-unsafe.sh

step "The runtime boundary"
ci/check-runtime.sh

step "Anonymity"
ci/check-anonymity.sh

step "Licences, sources and bans ($(cargo deny --version))"
cargo deny check bans licenses sources

step "Advisories ($(cargo audit --version))"
cargo deny check advisories
cargo audit

printf '\nAll checks passed.\n'
