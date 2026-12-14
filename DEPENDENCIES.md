# Dependencies

Every library the project uses, its version and why it was chosen. A library is
added to this file in the same commit that adds it to a `Cargo.toml`.

The evidence behind each choice is in [DECISIONS.md](DECISIONS.md), part 1.

## In use

The workspace has no library dependencies yet. Milestone 0 is the scaffold only.

## Chosen, added at a later milestone

Versions are the ones checked on 2026-12-14. The exact version is confirmed in
`Cargo.lock` when the library is added.

| Need | Library | Version | Licence | Used by | Milestone | Why |
| --- | --- | --- | --- | --- | --- | --- |
| Encoding | `borsh` | 1.9.0 | MIT or Apache-2.0 | all crates | 1 | Named in the specification. One canonical encoding for everything hashed or signed. |
| Hashing | `sha3` (RustCrypto) | 0.12.0 | MIT or Apache-2.0 | `sc-crypto` | 1 | The standard pure-Rust SHA3-256. Compiles to WASM. |
| Signatures | `aws-lc-rs` | exactly 1.20.0, feature `unstable` | ISC and Apache-2.0 | `sc-crypto` | 1 | Best maintained ML-DSA-44 with context strings. See V4. |
| Signature cross-check | `ml-dsa` (RustCrypto) | 0.1.3 | MIT or Apache-2.0 | `sc-crypto` tests only | 1 | Second implementation for a differential test. See V4. |
| Address text | `bech32` | 0.12.0 | MIT | `sc-crypto` | 1 | The reference Bech32m crate from the rust-bitcoin project. |
| Proof of work | RandomX (C++), official repository | v1.2.3, commit `12f2c2ff` | BSD-3-Clause | `sc-pow` | 3 | Named in the specification. The release line Monero runs. See V1. |
| RandomX build | `cmake` crate | 0.1.58 | MIT or Apache-2.0 | `sc-pow` build script | 3 | Drives RandomX's own build files, so no build logic is copied. |
| State commitment | `jmt` | 0.12.0 | Apache-2.0 | `sc-chain` | 4 | Named in the specification. See V5. |
| Storage | `redb` | 5.0.1 | MIT or Apache-2.0 | `sc-chain`, `sc-sharechain` | 5 | Preferred by the specification. Pure Rust, with atomic transactions. |
| Networking | `libp2p` | 0.57.1 | MIT | `sc-net` | 6 | Named in the specification. Gossipsub, request-response, Noise, Yamux. |
| Wallet key derivation | `argon2` (RustCrypto) | 0.6.0 | MIT or Apache-2.0 | `sc-wallet` | 7 | Argon2id, named in the specification. |
| Wallet encryption | `chacha20poly1305` (RustCrypto) | 0.11.0 | MIT or Apache-2.0 | `sc-wallet` | 7 | XChaCha20-Poly1305, named in the specification. |

Supporting libraries not named in the specification, such as an async runtime,
a command-line parser, a JSON-RPC server and a property-testing crate, are
chosen and recorded here when the milestone that needs them begins.

## Build tools

| Tool | Version | Why |
| --- | --- | --- |
| Rust | 1.100.1, pinned in `rust-toolchain.toml` | The language of the workspace. |
| C and C++ compiler | any recent GCC or Clang | Builds RandomX and the AWS-LC code inside `aws-lc-rs`. |
| CMake | 3.10 or later | Required by RandomX from milestone 3. Not needed by `aws-lc-rs`. |
| `cargo-deny` | 0.22.3 | Licence, source and advisory checks in CI. |
| `cargo-audit` | 0.23.0 | Advisory checks in CI. |
