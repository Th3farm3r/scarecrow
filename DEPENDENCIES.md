# Dependencies

Every library the project uses, its version and why it was chosen. A library is
added to this file in the same commit that adds it to a `Cargo.toml`.

The evidence behind each choice is in [DECISIONS.md](DECISIONS.md), part 1.
Exact versions of everything, including indirect dependencies, are in
`Cargo.lock`.

## In use

| Need | Library | Version | Licence | Used by | Why |
| --- | --- | --- | --- | --- | --- |
| Encoding | `borsh` | 1.9.0 | MIT or Apache-2.0 | `sc-primitives`, `sc-crypto`, and `sc-runtime` through `sc-primitives` | Named in the specification. One canonical encoding for everything hashed or signed. |
| Hashing | `sha3` (RustCrypto) | 0.12.0 | MIT or Apache-2.0 | `sc-crypto` | The standard pure-Rust SHA3-256. Compiles to WASM. |
| Signatures | `aws-lc-rs` | exactly 1.20.0, feature `unstable` | ISC and Apache-2.0. The AWS-LC code it builds adds MIT and BSD-3-Clause parts. | `sc-crypto` | Best maintained ML-DSA-44 with context strings. Pinned exactly because context strings sit behind `unstable`. See V4. |
| Address text | `bech32` | 0.12.0 | MIT | `sc-crypto` | The Bech32m crate from the rust-bitcoin project. |
| Proof of work | RandomX (C++), official repository, as a git submodule at `crates/sc-pow/vendor/RandomX` | v1.2.3, commit `12f2c2ff` | BSD-3-Clause | `sc-pow` | Named in the specification. Built from source by `sc-pow/build.rs` with one line changed, the Argon salt. Linked statically. See V1 to V3. |
| RandomX build | `cmake` crate | 0.1.58 | MIT or Apache-2.0 | `sc-pow` build script | Drives RandomX's own build files, so no build logic is copied. Brings in `cc` 1.14.0, by the same authors. |
| State commitment | `jmt` | exactly 0.12.0, default features off | Apache-2.0 | `sc-chain` | Named in the specification. See V5 and Q44. With default features off it brings no hash of its own and no storage: SHA3-256 is given to it from `sc-crypto`. Pinned exactly because the tree's shape is consensus. |
| Storage | `redb` | 5.0.1 | MIT or Apache-2.0 | `sc-sharechain`, `sc-chain` | Preferred by the specification. Pure Rust, with transactions, two-phase commit and an in-memory backend for tests. Depends only on `libc`. See Q59. |
| The error type of `jmt` | `anyhow` | 1.0.105 | MIT or Apache-2.0 | `sc-chain` | `jmt` reports storage errors as `anyhow::Error`, and a tree reader must name that type. Used for that one signature. |
| Networking | `libp2p` | 0.57.1, default features off; features `tokio`, `tcp`, `noise`, `yamux`, `gossipsub`, `request-response`, `macros`, `ed25519` | MIT | `sc-net` | Named in the specification, with gossipsub, request-response, Noise, Yamux and TCP. Only those features are on. |
| Async runtime | `tokio` | 1.54.2, default features off; features `rt`, `macros`, `sync`, `time` | MIT | `sc-net` | The runtime libp2p's TCP transport is built for. Each node runs one single-threaded runtime on its own thread, so nothing in the chain needs to be `Send`. |
| Async helpers | `futures` | 0.3.34 | MIT or Apache-2.0 | `sc-net` | The `AsyncRead` and `AsyncWrite` traits that libp2p's request-response codec is written against, and `StreamExt` for the swarm. libp2p depends on it already. |
| Logs | `tracing` | 0.1.44 | MIT | `sc-net`, `sc-node` | The logging facade libp2p and `jmt` already use, so all logs go one way. |
| Log output | `tracing-subscriber` | 0.3.24, default features off; features `fmt`, `std`, `ansi` | MIT | `sc-node` | Prints the logs of `scarecrowd` to standard error. No filter, file or network output. |

Milestone 2 added no library. `sc-runtime` depends only on `sc-primitives`,
and `sc-chain` on `sc-primitives`, `sc-crypto` and `sc-runtime`. Milestone 3
added RandomX and the `cmake` crate. `sc-pow` depends on `sc-primitives`.
Milestone 4 added `jmt` and `anyhow`. `sc-sharechain` depends on
`sc-primitives`, `sc-crypto` and `sc-pow`, `sc-chain` on those and
`sc-runtime` and `sc-sharechain`, and `sc-node` on `sc-primitives`, `sc-pow`,
`sc-sharechain` and `sc-chain`. Milestone 5 added `redb`, which brings only
`libc`. `sc-sharechain` now also uses `borsh` directly, to store shares.
Milestone 6 added `libp2p`, `tokio`, `futures`, `tracing` and
`tracing-subscriber`. `sc-net` depends on `sc-primitives`, `sc-crypto`,
`sc-pow`, `sc-sharechain` and `sc-chain`, and `sc-node` now also on `sc-net`.

`libp2p` brings many libraries with it. They include the Noise handshake
(`snow`, with `curve25519-dalek`, `chacha20poly1305`, `blake2` and `sha2`),
`ed25519-dalek` for peer IDs, `yamux`, `hashlink` and `foldhash` for
gossipsub's caches, `prost` for gossipsub's wire format, and `rand`. None of
them touches consensus: shares, blocks and transactions are hashed and
signed by `sc-crypto` alone, and gossip messages are identified by their
SHA3-256 hash. `foldhash` is under the Zlib licence, which `deny.toml` now
allows. `libp2p-swarm` pins `wasm-bindgen-futures` exactly, which holds
`js-sys` and `wasm-bindgen` at older versions than milestone 5 locked. Those
crates are built only for WebAssembly targets, never for the node.

`jmt` brings these libraries with it: `ahash`, `borsh`, `digest` 0.10,
`hashbrown` 0.13, `hex`, `itertools`, `mirai-annotations`, `num-derive`,
`num-traits`, `serde` and `tracing`, and what they need in turn. None of them
is a hash function or reads the network or the clock. `ahash` and `hashbrown`
are used by the crate's in-memory caches, never for a value that reaches a
root. All are under MIT or Apache-2.0, and `cargo deny` checks that on every
run.

## In use, tests only

These are never linked into a binary.

| Need | Library | Version | Licence | Used by | Why |
| --- | --- | --- | --- | --- | --- |
| Signature cross-check | `ml-dsa` (RustCrypto) | exactly 0.1.3 | MIT or Apache-2.0 | `sc-crypto` tests | A second ML-DSA-44 implementation. Every known-answer vector runs through both. See V4. |
| Property tests | `proptest` | 1.12.0 | MIT or Apache-2.0 | `sc-primitives`, `sc-crypto`, `sc-runtime`, `sc-pow`, `sc-sharechain` and `sc-chain` tests | The most widely used property-testing crate for Rust. Shrinks failing cases to small ones. |
| A stored tree to compare against | `jmt`, feature `mocks` | exactly 0.12.0 | Apache-2.0 | `sc-chain` tests | The crate's own in-memory store. A property test writes the same entries in several versions and random order, and requires the same root as the tree built from nothing. Brings `parking_lot`. |
| Reading test vectors | `serde_json` | 1.0.157 | MIT or Apache-2.0 | `sc-crypto` tests | Reads the NIST and Wycheproof vector files, which are JSON. |

## Test vectors

Kept under `crates/sc-crypto/tests/vectors`, with their notices in the README
there.

| Vectors | Source | Licence |
| --- | --- | --- |
| ML-DSA-44 key generation and signature verification | NIST ACVP-Server repository, commit `c719d09b`, reduced to the ML-DSA-44 groups | NIST software notice |
| ML-DSA-44 verification edge cases | Project Wycheproof, commit `20b25694`, unchanged | Apache-2.0 |
| RandomX hashes under the Scarecrow salt | Written by a C++ program in the repository that calls RandomX v1.2.3 | Ours |
| RandomX reference hash tests | RandomX v1.2.3, `src/tests/tests.cpp` | BSD-3-Clause |
| LWMA-1 reference function | Issue 3 of `zawy12/difficulty-algorithms` on GitHub, fetched 2026-12-14, unchanged | MIT |
| LWMA-1 results | Written by a C++ program in the repository that compiles the reference unchanged | Ours |

Vectors written by scripts in the repository, each from the specification's
own words and with nothing shared with the Rust code:

| Vectors | Script | Checks |
| --- | --- | --- |
| RFC 6962 roots with SHA3-256 | `crates/sc-crypto/tests/vectors/crypto_vectors.py` | `tx_root` |
| Sparse Merkle tree roots | `crates/sc-chain/tests/vectors/state_tree_vectors.py` | The state root, without the `jmt` crate |
| The genesis header and ID, and 216 payout divisions | `crates/sc-chain/tests/vectors/chain_vectors.py` | The genesis block and `divide_miner_pool` |

## Chosen, added at a later milestone

Versions are the ones checked on 2026-12-14. The exact version is confirmed in
`Cargo.lock` when the library is added.

| Need | Library | Version | Licence | Used by | Milestone | Why |
| --- | --- | --- | --- | --- | --- | --- |
| Storage | `redb` | 5.0.1 | MIT or Apache-2.0 | `sc-chain`, `sc-sharechain` | 5 | Preferred by the specification. Pure Rust, with atomic transactions. |
| Wallet key derivation | `argon2` (RustCrypto) | 0.6.0 | MIT or Apache-2.0 | `sc-wallet` | 7 | Argon2id, named in the specification. |
| Wallet encryption | `chacha20poly1305` (RustCrypto) | 0.11.0 | MIT or Apache-2.0 | `sc-wallet` | 7 | XChaCha20-Poly1305, named in the specification. |

Supporting libraries not named in the specification, such as a JSON-RPC
server, are chosen and recorded here when the milestone that needs them
begins. `scarecrowd` reads its few options without a parser library.

## Licences allowed

`deny.toml` allows MIT, Apache-2.0, ISC, BSD-3-Clause, Unicode-3.0 and Zlib. All are
permissive and compatible with shipping this workspace under MIT or Apache-2.0.
Unicode-3.0 covers `unicode-ident`, which the derive macros use at build time.
Zlib covers `foldhash`, which gossipsub uses through `hashbrown`.

## Build tools

| Tool | Version | Why |
| --- | --- | --- |
| Rust | 1.100.1, pinned in `rust-toolchain.toml` | The language of the workspace. |
| Rust target `wasm32-unknown-unknown` | installed by `rust-toolchain.toml` | `ci/check-runtime.sh` builds `sc-runtime` for it, to prove the runtime still compiles to WASM. Nothing runs as WASM in phase 1. |
| C and C++ compiler | GCC 13.3 is what the checks run with | Builds the AWS-LC code inside `aws-lc-rs`, RandomX, and the two vector generators. The LWMA-1 generator needs the 128-bit integer type of GCC and Clang. |
| CMake | 3.10 or later; 4.5.1 is what the checks run with | Required by RandomX. Not needed by `aws-lc-rs`. |
| Python 3 | any | Only to regenerate the independent test vectors. Not needed to build or test. |
| `sha256sum` | any | `ci/check-lwma.sh` checks that the LWMA-1 reference file is unchanged. |
| `cargo-deny` | 0.22.3 | Licence, source and advisory checks in `ci/check.sh`. |
| `cargo-audit` | 0.23.0 | Advisory checks in `ci/check.sh`. |
