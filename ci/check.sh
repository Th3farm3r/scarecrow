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

step "RandomX: fast mode against light mode, and the compiler against the interpreter"
cargo test --locked --package sc-pow --test randomx -- --ignored

step "The miner with real RandomX: one share on 1 thread and on many, and one block"
cargo test --locked --package sc-node --test miner -- --ignored the_search_finds one_node_mines_a_block

step "Mining switched on and off over the RPC, with real RandomX"
cargo test --locked --package sc-node --test rpc -- --ignored start_mining_runs_the_real_miner the_waiting_miner_begins_at_the_start the_miner_begins_once_a_peer_connects

step "The stand-in for RandomX is used by test code only"
ci/check-fake-pow.sh

step "RandomX: the pinned source, its reference tests, the vectors and the self-test"
ci/check-randomx.sh

step "LWMA-1: the vectors come from the unchanged reference"
ci/check-lwma.sh

step "unsafe appears only in the RandomX binding"
ci/check-unsafe.sh

step "The runtime boundary"
ci/check-runtime.sh

step "The release lists: one signed list, scarecrow-release in both archives"
ci/check-release-list.sh

step "Workflows: actions pinned by hash, release files only from passed runs"
python3 -I ci/check-workflows.py

step "Anonymity"
ci/check-anonymity.sh
sh ci/check-anonymity-cases.sh

step "Texts for people: the figures match the code"
sh ci/check-figures.sh

step "Licences, sources and bans ($(cargo deny --version))"
cargo deny check bans licenses sources

step "Advisories ($(cargo audit --version))"
# cargo-deny takes what crates.io said when each crate was last asked for here,
# and misses a crate withdrawn since. This asks again, and changes nothing.
cargo update --dry-run --quiet
cargo deny check advisories
cargo audit

printf '\nAll checks passed.\n'
