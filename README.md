# Scarecrow

Scarecrow is an experimental proof-of-work blockchain. This repository holds
phase 1: a public test network with RandomX mining, a built-in share-chain pool
and post-quantum accounts signed with ML-DSA-44.

The coin is called straw. One straw divides into 100,000,000 wisps.

## Status

Milestone 6 of 7 is complete. Built and tested so far:

- the types, encoding, hashing, signatures and addresses;
- the state transition: the runtime decides whether a transfer is acceptable
  and returns balance changes, and the host decides who may act, checks the
  exact effect of those changes, and keeps the nonces, the stored keys and the
  reward lock;
- proof of work: the RandomX binding with the Scarecrow salt, the key
  schedule, the difficulty target and the LWMA-1 difficulty algorithm;
- both chains on one node: the share rules, uncles and the payout window, the
  block rules, the state root, the genesis block, fork choice for blocks and
  shares, and a miner;
- storage: blocks, shares and a state tree with one version per block of the
  best chain, written in one transaction per block, with share pruning;
- networking: the handshake, gossip of shares, blocks and transactions, sync
  from genesis, the transaction pool, peer scoring and bans, the stored peer
  list, proof-of-work checks on worker threads, and the `scarecrowd` options
  for the network, the data directory, seed peers and listen addresses.

`scarecrowd` joins the network, syncs and relays, but does not mine or serve
RPC yet: those are the last milestone. The repository names no public seed
peers until then.

## Running a node

```
scarecrowd --network testnet --data-dir <path> --seed /ip4/<address>/tcp/28280
```

`--network testnet` is the only network. `--data-dir` defaults to
`.scarecrow/testnet` in the home directory. `--seed` may be given more than
once. The node listens for peers on TCP port 28280 on every IPv4 interface;
`--listen <ip:port>`, which may be repeated, chooses other addresses, such
as `--listen [::]:28280` for IPv6. It keeps at most 8 outbound and 64
inbound connections, checks proof of work on half the cores, at most four,
and logs to standard error.

## Layout

| Crate | Holds |
| --- | --- |
| `sc-primitives` | Types, constants, encoding |
| `sc-crypto` | Hashing, the transaction tree, the signature wrapper, address derivation |
| `sc-pow` | The RandomX binding, key handling, the difficulty target and LWMA-1 |
| `sc-runtime` | The pure transaction function and its rules: amount, fee, recipient and balance |
| `sc-sharechain` | Share validation, uncles, the payout window, the shares a node knows, share storage and pruning |
| `sc-chain` | Host rules and host state, rewards and the lock schedule, the state root, the genesis block, block validation, fork choice, block templates, the database and the stored state tree |
| `sc-net` | The handshake, gossip, sync, peer scoring and bans, the peer list, the transaction pool and the proof-of-work workers |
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
`cargo install --locked cargo-deny cargo-audit`. Two steps build the RandomX
dataset and need 2 GB of free memory.

Consensus tests build chains of thousands of blocks with a stand-in for
RandomX, kept in `testing/` and reachable from test code only. The miner is
tested with real RandomX. One test mines 200 blocks that way and takes about
two hours, so it is run by hand:

```
cargo test -p sc-node --test miner -- --ignored --nocapture one_node_mines_200_blocks
```
