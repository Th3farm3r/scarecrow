# Scarecrow

Scarecrow is an experimental proof-of-work blockchain. This repository holds
phase 1: a public test network with RandomX mining, a built-in share-chain pool
and post-quantum accounts signed with ML-DSA-44.

The coin is called straw. One straw divides into 100,000,000 wisps.

## Status

Milestone 1 of 7 is complete: the types, constants, canonical encoding,
hashing, signature wrapper and addresses are built and tested. There is no
working node yet.

## Layout

| Crate | Holds |
| --- | --- |
| `sc-primitives` | Types, constants, encoding |
| `sc-crypto` | Hashing, the signature wrapper, address derivation |
| `sc-pow` | The RandomX binding and key handling |
| `sc-runtime` | The state transition: accounts, transfers, fees, reward crediting |
| `sc-sharechain` | Share validation, the payout window, share storage |
| `sc-chain` | Block validation, fork choice, difficulty, storage |
| `sc-net` | Peer-to-peer networking and sync |
| `sc-node` | The `scarecrowd` binary, miner and RPC |
| `sc-wallet` | The `scarecrow-cli` binary |

## Checks

Run every check that CI runs:

```
ci/check.sh
```

The script needs `cargo-deny` and `cargo-audit`, installed with
`cargo install --locked cargo-deny cargo-audit`. Building needs a C compiler
for the signature library.

## Records

- [DECISIONS.md](DECISIONS.md) records what was verified before coding, the
  decisions taken and the open questions.
- [DEPENDENCIES.md](DEPENDENCIES.md) lists each library, its version and why it
  was chosen.

## Licence

Licensed under either of the [MIT licence](LICENSE-MIT) or the
[Apache Licence, Version 2.0](LICENSE-APACHE), at your option.
