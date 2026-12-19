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
| Signatures | `aws-lc-rs` | exactly 1.20.0, feature `unstable` | ISC and Apache-2.0. The AWS-LC code it builds adds MIT and BSD-3-Clause parts. | `sc-crypto` | Best maintained ML-DSA-87 with context strings. Pinned exactly because context strings sit behind `unstable`. See V4 and Q135. |
| Address text | `bech32` | 0.12.0 | MIT | `sc-crypto` | The Bech32m crate from the rust-bitcoin project. |
| Proof of work | RandomX (C++), official repository, as a git submodule at `crates/sc-pow/vendor/RandomX` | v1.2.3, commit `12f2c2ff` | BSD-3-Clause | `sc-pow` | Named in the specification. Built from source by `sc-pow/build.rs` with one line changed, the Argon salt. Linked statically. See V1 to V3. |
| RandomX build | `cmake` crate | 0.1.58 | MIT or Apache-2.0 | `sc-pow` build script | Drives RandomX's own build files, so no build logic is copied. Brings in `cc` 1.14.0, by the same authors. |
| State commitment | `jmt` | exactly 0.12.0, default features off | Apache-2.0 | `sc-chain` | Named in the specification. See V5 and Q44. With default features off it brings no hash of its own and no storage: SHA3-256 is given to it from `sc-crypto`. Pinned exactly because the tree's shape is consensus. |
| Storage | `redb` | 5.0.1 | MIT or Apache-2.0 | `sc-sharechain`, `sc-chain` | Preferred by the specification. Pure Rust, with transactions, two-phase commit and an in-memory backend for tests. Depends only on `libc`. See Q59. |
| The error type of `jmt` | `anyhow` | 1.0.105 | MIT or Apache-2.0 | `sc-chain` | `jmt` reports storage errors as `anyhow::Error`, and a tree reader must name that type. Used for that one signature. |
| Networking | `libp2p` | 0.57.1, default features off; features `tokio`, `tcp`, `noise`, `yamux`, `gossipsub`, `request-response`, `macros`, `ed25519` | MIT | `sc-net` | Named in the specification, with gossipsub, request-response, Noise, Yamux and TCP. Only those features are on. |
| Async runtime | `tokio` | 1.54.2, default features off; features `rt`, `macros`, `net`, `sync`, `time` | MIT | `sc-net` | The runtime libp2p's TCP transport is built for. Each node runs one single-threaded runtime on its own thread, so nothing in the chain needs to be `Send`. |
| Async helpers | `futures` | 0.3.34 | MIT or Apache-2.0 | `sc-net` | The `AsyncRead` and `AsyncWrite` traits that libp2p's request-response codec is written against, and `StreamExt` for the swarm. libp2p depends on it already. |
| Logs | `tracing` | 0.1.44 | MIT | `sc-net`, `sc-node` | The logging facade libp2p and `jmt` already use, so all logs go one way. |
| Log output | `tracing-subscriber` | 0.3.24, default features off; features `fmt`, `std`, `ansi` | MIT | `sc-node` | Prints the logs of `scarecrowd` to standard error. No filter, file or network output. |
| RPC server | `jsonrpsee` | 0.26.2, default features off; feature `server` | MIT | `sc-node` | JSON-RPC 2.0 over HTTP and WebSocket on one port, with subscriptions, which `subscribe` needs. Runs on `tokio`, which the node already uses. Widely used, by Polkadot among others. |
| RPC client | `jsonrpsee-http-client` and `jsonrpsee-core`, feature `client` | 0.26.2, default features off | MIT | `sc-wallet` | The same project's HTTP client. Used directly rather than through `jsonrpsee`, because that turns on TLS, which brings `rustls` and a root certificate bundle under a licence `deny.toml` does not allow. The wallet talks to a node on a loopback address over plain HTTP and needs none of it. |
| RPC requests | `http` | 1.6.0 | MIT or Apache-2.0 | `sc-node`, `sc-wallet` | The types of `hyper` and `jsonrpsee` for headers, hosts and URLs. Reads the Host header, and checks that the wallet's URL is a loopback one. Already in the build through them. |
| RPC checks | `tower` | 0.5.3, default features off; feature `util` | MIT | `sc-node` | The service interface of `jsonrpsee`'s server. Puts the Host and token checks in front of it. Already in the build through it. |
| TLS for `--rpc-public` | `tokio-rustls`, with `rustls` | 0.26.6 and 0.23.49, default features off; feature `aws_lc_rs` | MIT or Apache-2.0; `rustls` also ISC | `sc-node` | The standard Rust TLS library. Runs on the `aws-lc-rs` the node already links, so it adds no second cryptography library. Server side only: no root certificates. See Q108. |
| Names in a certificate | `rustls-webpki` | 0.103.17, default features off; feature `std` | ISC | `sc-node` | Tells whether the certificate of `--rpc-public` is for the name in a Host header, as a TLS client would. `rustls` brings it. See Q107. |
| Free memory | `sysinfo` | 0.40.5, default features off; feature `system` | MIT | `sc-node` | Says how much memory is free, so the RPC can tell whether the machine can mine. Reads `/proc/meminfo` on Linux and asks Windows there, without `unsafe` in this workspace. The most used library for it. Only its memory figures are used. |
| Private files on Windows | `windows-sys` | 0.61.2 | MIT or Apache-2.0 | `sc-private-file`, on Windows only | Microsoft's own declarations of Windows' functions. Sets the access control list of the key file and the RPC token, and lowers the priority of the node's extra proof-of-work checkers (Q142). `tokio` and others already bring this version. Its calls need `unsafe`, which stays in one module. See Q127. |
| Thread priority on Linux | `libc` | 0.2.191 | MIT or Apache-2.0 | `sc-private-file`, on Linux only | The C library's declarations. Lowers the priority of the node's extra proof-of-work checkers while it catches up, so the computer stays usable. `redb`, `tokio` and others already bring this version, so the build has no new crate. The call needs `unsafe`, which stays in one module. See Q142. |
| RPC values | `serde` | 1.0.230, feature `derive` | MIT or Apache-2.0 | `sc-node`, `sc-wallet` | Turns the RPC's views into JSON and back. `jsonrpsee` is built on it. |
| JSON | `serde_json` | 1.0.157 | MIT or Apache-2.0 | `sc-node`, `sc-wallet` | The JSON `jsonrpsee` uses. Was test-only until milestone 7. |
| Hex | `hex` | 0.4.3 | MIT or Apache-2.0 | `sc-node`, `sc-wallet` | IDs and raw transactions travel as hex in the RPC. Already in the build through `jmt`. |
| Recovery phrase | `bip39` | 3.0.0, default features off; feature `std` | CC0-1.0 | `sc-wallet` | From the rust-bitcoin project. Only its English word list, its word encoding and its checksum are used, as the specification asks: never its seed derivation. Brings `bitcoin_hashes` for the checksum's SHA-256, and `unicode-normalization`, which the wallet does not call: it accepts the ASCII English words only. |
| Key seeds | `hkdf` (RustCrypto) | 0.13.0 | MIT or Apache-2.0 | `sc-wallet` | HKDF, named in the specification, over `sha3` 0.12. Brings `hmac` 0.13.0. The wallet uses `SimpleHkdf`, the form that works with any hash, because `sha3` 0.12 does not offer the interface the faster form needs. The output is the same RFC 5869 HKDF, as the independent vectors show. See Q100. |
| Key file key | `argon2` (RustCrypto) | 0.6.0, default features off; feature `alloc` | MIT or Apache-2.0 | `sc-wallet` | Argon2id, named in the specification. Brings `blake2` 0.11 and `base64ct`. |
| Key file encryption | `chacha20poly1305` (RustCrypto) | 0.11.0, default features off; feature `alloc` | MIT or Apache-2.0 | `sc-wallet` | XChaCha20-Poly1305, named in the specification. The 24-byte nonce can be random without a counter. |
| Random numbers | `getrandom` | 0.4.4 | MIT or Apache-2.0 | `sc-node`, `sc-wallet`, `sc-release` | The operating system's random source, for the RPC token, for the wallet's entropy, salt and nonce, and for release keys and signatures. Works on Linux, macOS and Windows. |
| Passphrase entry | `rpassword` | 7.5.5 | Apache-2.0 | `sc-wallet` | Reads the passphrase from the terminal without showing it, on Unix and Windows. Brings `rtoolbox`, by the same author. |
| Release signatures | `slh-dsa` (RustCrypto) | exactly 0.2.0; features `alloc`, `zeroize`, and `pkcs8` by default | MIT or Apache-2.0 | `sc-release` | SLH-DSA-SHA2-128s, named in the specification. The maintained pure-Rust implementation of FIPS 205, by the authors of the other RustCrypto libraries here. It has not been audited, as its own README says; key generation, signing and verification are checked against NIST's vectors. It signs releases only: no node or wallet uses it. See Q118. |
| Wiping secrets | `zeroize` | 1.9.2 | MIT or Apache-2.0 | `sc-wallet` | Clears the entropy, key seeds, phrase and passphrase from memory when they are dropped. Already in the build through the RustCrypto crates. |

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
Milestone 7 added `jsonrpsee`, `serde`, `hex` and `serde_json` for the RPC,
and for the wallet `bip39`, `hkdf`, `argon2`, `chacha20poly1305`,
`getrandom`, `rpassword` and `zeroize`. `sc-node` now also depends on
`sc-crypto`, and `sc-wallet` on `sc-primitives` and `sc-crypto`. `tokio`
gains `rt-multi-thread` and `net` in `sc-node`, for the RPC server's
runtime. Revision 10 added `tokio-rustls`, `rustls-webpki`, `http`, `tower`
and `getrandom` to `sc-node`, and `http` to `sc-wallet`, for the RPC's
security. The apps' milestone A1 added `sysinfo` to `sc-node`, and the
crate `sc-private-file`, which `sc-node` and `sc-wallet` use.

`jsonrpsee`'s server brings `hyper`, `http`, `tower` and `soketto`, its
WebSocket library. None of them touches consensus: the RPC reads the node
through the same command channel as the miner.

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
| Signature cross-check | `ml-dsa` (RustCrypto) | exactly 0.1.3 | MIT or Apache-2.0 | `sc-crypto` tests | A second ML-DSA-87 implementation. Every known-answer vector runs through both. See V4 and Q135. |
| Property tests | `proptest` | 1.12.0 | MIT or Apache-2.0 | `sc-primitives`, `sc-crypto`, `sc-runtime`, `sc-pow`, `sc-sharechain` and `sc-chain` tests | The most widely used property-testing crate for Rust. Shrinks failing cases to small ones. |
| A stored tree to compare against | `jmt`, feature `mocks` | exactly 0.12.0 | Apache-2.0 | `sc-chain` tests | The crate's own in-memory store. A property test writes the same entries in several versions and random order, and requires the same root as the tree built from nothing. Brings `parking_lot`. |
| Reading test vectors | `serde_json` | 1.0.157 | MIT or Apache-2.0 | `sc-crypto` and `sc-wallet` tests | Reads the NIST, Wycheproof and wallet vector files, which are JSON. |
| Key cross-check | `ml-dsa` (RustCrypto) | exactly 0.1.3 | MIT or Apache-2.0 | `sc-wallet` tests | Each wallet key seed is turned into a key by both ML-DSA-87 libraries, which must agree. |
| RPC clients | `jsonrpsee-http-client`, `jsonrpsee-ws-client` and `jsonrpsee-core`, default features off | 0.26.2 | MIT | `sc-node` tests | Call the RPC over HTTP, and `subscribe` over WebSocket, without TLS. |
| Certificates | `rcgen` | 0.14.12, default features off; features `aws_lc_rs`, `pem` | MIT or Apache-2.0 | `sc-node` tests | Makes the self-signed certificates of the TLS tests as they run, so no private key is in the repository. By the authors of `rustls`. |

## Test vectors

Kept under `crates/sc-crypto/tests/vectors`, with their notices in the README
there, unless the table says otherwise.

| Vectors | Source | Licence |
| --- | --- | --- |
| ML-DSA-87 key generation and signature verification | NIST ACVP-Server repository, commit `c719d09b`, reduced to the ML-DSA-87 groups | NIST software notice |
| ML-DSA-87 verification edge cases | Project Wycheproof, commit `20b25694`, unchanged | Apache-2.0 |
| SLH-DSA-SHA2-128s key generation, signing and signature verification | NIST ACVP-Server repository, commit `c719d09b`, reduced to the SLH-DSA-SHA2-128s groups, in `crates/sc-release/tests/vectors` | NIST software notice |
| RandomX hashes under the Scarecrow salt | Written by a C++ program in the repository that calls RandomX v1.2.3 | Ours |
| RandomX reference hash tests | RandomX v1.2.3, `src/tests/tests.cpp` | BSD-3-Clause |
| LWMA-1 reference function | Issue 3 of `zawy12/difficulty-algorithms` on GitHub, fetched 2026-12-14, unchanged | MIT |
| LWMA-1 results | Written by a C++ program in the repository that compiles the reference unchanged | Ours |
| BIP39 recovery phrases: the eight 24-word English vectors | `vectors.json` of `trezor/python-mnemonic`, the BIP39 reference implementation, fetched 2026-12-15 | MIT |

Vectors written by scripts in the repository, each from the specification's
own words and with nothing shared with the Rust code:

| Vectors | Script | Checks |
| --- | --- | --- |
| RFC 6962 roots with SHA3-256 | `crates/sc-crypto/tests/vectors/crypto_vectors.py` | `tx_root` |
| Sparse Merkle tree roots | `crates/sc-chain/tests/vectors/state_tree_vectors.py` | The state root, without the `jmt` crate |
| The genesis header and ID, and 216 payout divisions | `crates/sc-chain/tests/vectors/chain_vectors.py` | The genesis block and `divide_miner_pool` |
| Wallet key seeds: HKDF-SHA3-256 of each BIP39 vector's entropy for six address numbers, with Python's `hmac` and `hashlib` | `crates/sc-wallet/tests/vectors/generate.py` | `key_seed`, and through it the addresses a phrase restores |

## Chosen, added at a later milestone

Versions are the ones checked on 2026-12-14. The exact version is confirmed in
`Cargo.lock` when the library is added.

| Need | Library | Version | Licence | Used by | Milestone | Why |
| --- | --- | --- | --- | --- | --- | --- |
Every library chosen ahead is now in use. `scarecrowd` and `scarecrow-cli`
read their few options without a parser library.

## Fuzzing

The fuzz targets in `fuzz/` are a separate crate with its own `Cargo.lock`,
outside the workspace, so `ci/check.sh` and its `cargo deny` run do not see
them. They run with `ci/fuzz.sh`.

| Need | Library | Version | Licence | Why |
| --- | --- | --- | --- | --- |
| Fuzzing | `libfuzzer-sys` | 0.4.13 | MIT, Apache-2.0 and NCSA | The library `cargo fuzz` is built around: LLVM's libFuzzer, with coverage guidance. |
| Reading sync messages from bytes | `futures` and `libp2p` | 0.3.34 and 0.57.1, as in the workspace | as above | The network target reads messages through the node's own codec, which is written against these. |

## Licences allowed

`deny.toml` allows MIT, Apache-2.0, ISC, BSD-3-Clause, Unicode-3.0, Zlib and
CC0-1.0. All are permissive and compatible with shipping this workspace under
MIT or Apache-2.0.
Unicode-3.0 covers `unicode-ident`, which the derive macros use at build time.
Zlib covers `foldhash`, which gossipsub uses through `hashbrown`. CC0-1.0, a
public-domain dedication, covers `bip39` and `bitcoin_hashes`, which the
wallet uses for its recovery phrase.

## Build tools

| Tool | Version | Why |
| --- | --- | --- |
| Rust | 1.100.1, pinned in `rust-toolchain.toml` | The language of the workspace. |
| Rust target `wasm32-unknown-unknown` | installed by `rust-toolchain.toml` | `ci/check-runtime.sh` builds `sc-runtime` for it, to prove the runtime still compiles to WASM. Nothing runs as WASM in phase 1. |
| C and C++ compiler | GCC 13.3 is what the checks run with | Builds the AWS-LC code inside `aws-lc-rs`, RandomX, and the two vector generators. The LWMA-1 generator needs the 128-bit integer type of GCC and Clang. |
| Visual Studio's C++ tools | 2026, version 18.12.1, is what GitHub's runner holds | Windows only: compiles and links what GCC does on Linux. |
| NASM | 2.16.03, checked against its SHA-256 in `ci/install-nasm.sh` | Windows only: assembles the AWS-LC code inside `aws-lc-rs`. |
| CMake | 3.10 or later; 4.5.1 is what the checks run with | Required by RandomX. Not needed by `aws-lc-rs`. |
| Python 3 | any | Only to regenerate the independent test vectors. Not needed to build or test. |
| `sha256sum` | any | `ci/check-lwma.sh` checks that the LWMA-1 reference file is unchanged. |
| Release image | `docker.io/library/rust`, tag `1.100.1-bookworm`, pinned by digest in `release/build.sh` | `release/build.sh` builds releases in it. Debian 12, with GCC 12, glibc 2.36 and Python 3. See Q119. |
| CMake for releases | 4.5.1, from Kitware's own release, checked against its SHA-256 | The image has no CMake. |
| podman or docker | any | Runs the release image. Only needed to build a release. |
| `cargo-deny` | 0.22.3 | Licence, source and advisory checks in `ci/check.sh`. |
| `cargo-audit` | 0.23.0 | Advisory checks in `ci/check.sh`. |
| Rust nightly | any recent; 2026-12-14 is what the fuzzing ran with | Only for `ci/fuzz.sh`: libFuzzer needs the sanitizer options of nightly Rust. Not needed to build or test. |
| `cargo-fuzz` | 0.13.2 | Builds and runs the fuzz targets in `ci/fuzz.sh`. |
