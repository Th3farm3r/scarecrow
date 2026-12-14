# Scarecrow

Scarecrow is an experimental proof-of-work blockchain. This repository holds
phase 1: a public test network with RandomX mining, a built-in share-chain pool
and post-quantum accounts signed with ML-DSA-44.

The coin is called straw. One straw divides into 100,000,000 wisps.

## Status

Milestone 3 of 7 is complete. Built and tested so far:

- the types, encoding, hashing, signatures and addresses;
- the state transition: the runtime decides whether a transfer is acceptable
  and returns balance changes, and the host decides who may act, checks the
  exact effect of those changes, and keeps the nonces, the stored keys and the
  reward lock;
- proof of work: the RandomX binding with the Scarecrow salt, the key
  schedule, the difficulty target and the LWMA-1 difficulty algorithm.

There is no working node yet.

## Layout

| Crate | Holds |
| --- | --- |
| `sc-primitives` | Types, constants, encoding |
| `sc-crypto` | Hashing, the signature wrapper, address derivation |
| `sc-pow` | The RandomX binding, key handling, the difficulty target and LWMA-1 |
| `sc-runtime` | The pure transaction function and its rules: amount, fee, recipient and balance |
| `sc-sharechain` | Share validation, the payout window, share storage |
| `sc-chain` | Host rules and host state, rewards and the lock schedule, block validation, fork choice, storage |
| `sc-net` | Peer-to-peer networking and sync |
| `sc-node` | The `scarecrowd` binary, miner and RPC |
| `sc-wallet` | The `scarecrow-cli` binary |

## Building

RandomX is a git submodule. After cloning, fetch it:

```
git submodule update --init
```

Building needs a C and C++ compiler and CMake. The build script of `sc-pow`
builds RandomX with one line changed, the Argon salt, and fails if it cannot
make that change.

## Checks

Run every check that CI runs:

```
ci/check.sh
```

The script needs `cargo-deny` and `cargo-audit`, installed with
`cargo install --locked cargo-deny cargo-audit`. One step builds the RandomX
dataset and needs 2 GB of free memory.
