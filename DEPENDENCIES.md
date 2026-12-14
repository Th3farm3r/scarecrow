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

Milestone 2 added no library. `sc-runtime` depends only on `sc-primitives`,
and `sc-chain` on `sc-primitives`, `sc-crypto` and `sc-runtime`. Milestone 3
added RandomX and the `cmake` crate. `sc-pow` depends on `sc-primitives`.

## In use, tests only

These are never linked into a binary.

| Need | Library | Version | Licence | Used by | Why |
| --- | --- | --- | --- | --- | --- |
| Signature cross-check | `ml-dsa` (RustCrypto) | exactly 0.1.3 | MIT or Apache-2.0 | `sc-crypto` tests | A second ML-DSA-44 implementation. Every known-answer vector runs through both. See V4. |
| Property tests | `proptest` | 1.12.0 | MIT or Apache-2.0 | `sc-primitives`, `sc-crypto`, `sc-runtime` and `sc-chain` tests | The most widely used property-testing crate for Rust. Shrinks failing cases to small ones. |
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

## Chosen, added at a later milestone

Versions are the ones checked on 2026-12-14. The exact version is confirmed in
`Cargo.lock` when the library is added.

| Need | Library | Version | Licence | Used by | Milestone | Why |
| --- | --- | --- | --- | --- | --- | --- |
| State commitment | `jmt` | 0.12.0 | Apache-2.0 | `sc-chain` | 4 | Named in the specification. See V5. |
| Storage | `redb` | 5.0.1 | MIT or Apache-2.0 | `sc-chain`, `sc-sharechain` | 5 | Preferred by the specification. Pure Rust, with atomic transactions. |
| Networking | `libp2p` | 0.57.1 | MIT | `sc-net` | 6 | Named in the specification. Gossipsub, request-response, Noise, Yamux. |
| Wallet key derivation | `argon2` (RustCrypto) | 0.6.0 | MIT or Apache-2.0 | `sc-wallet` | 7 | Argon2id, named in the specification. |
| Wallet encryption | `chacha20poly1305` (RustCrypto) | 0.11.0 | MIT or Apache-2.0 | `sc-wallet` | 7 | XChaCha20-Poly1305, named in the specification. |

Supporting libraries not named in the specification, such as an async runtime,
a command-line parser and a JSON-RPC server, are chosen and recorded here when
the milestone that needs them begins.

## Licences allowed

`deny.toml` allows MIT, Apache-2.0, ISC, BSD-3-Clause and Unicode-3.0. All are
permissive and compatible with shipping this workspace under MIT or Apache-2.0.
Unicode-3.0 covers `unicode-ident`, which the derive macros use at build time.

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
