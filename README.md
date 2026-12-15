# Scarecrow

Scarecrow is an experimental proof-of-work blockchain. This repository holds
phase 1: a public test network with RandomX mining, a built-in share-chain pool
and post-quantum accounts signed with ML-DSA-44.

The coin is called straw. One straw divides into 100,000,000 wisps.

## Status

Milestone 7, the last of phase 1, is built and tested. It is complete once
the public test network has run for 7 days. Built and tested:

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
  for the network, the data directory, seed peers and listen addresses;
- mining in `scarecrowd`, the JSON-RPC interface for apps, and
  `scarecrow-cli`, the wallet, with its recovery phrase and encrypted key
  file;
- fuzz targets for every decoder of what peers send, and dependency audits.

The repository names no public seed peers yet: they are added when the seed
hosts are named.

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

### Mining

```
scarecrowd --mine --address <address> [--threads <n>]
```

The miner uses RandomX's fast mode, which needs about 2 GB of memory, and by
default half the cores. Rewards go to `--address`, which must be an address
the wallet can sign for. They unlock after the lock period: `scarecrow-cli
balance` shows when.

### RPC

The node serves JSON-RPC 2.0 over HTTP and WebSocket on
`127.0.0.1:28281`, or the loopback address `--rpc-bind <ip:port>` gives. That
address serves every method, to callers that hold the node's token. The node
writes a new token at each start to `rpc-cookie` in its data directory, and
each request carries it:

```
curl -H "Authorization: Bearer $(cat <data-dir>/rpc-cookie)" \
    -H "Content-Type: application/json" \
    -d '{"jsonrpc":"2.0","id":1,"method":"get_info"}' http://127.0.0.1:28281
```

`--rpc-public <ip:port>` opens a second address that serves the read methods
only, without a token. Unless it is a loopback address, it needs a TLS
certificate and key, both PEM:

```
scarecrowd --rpc-public 0.0.0.0:443 \
    --rpc-public-cert <file> --rpc-public-key <file>
```

Every address refuses a request whose Host header it does not serve: a
loopback address serves loopback names, and a certificate adds the names it
is for. A reverse proxy in front of a loopback address must send a loopback
Host header.

| Method | Parameters | Returns |
| --- | --- | --- |
| `get_info` | | Best block and share, their difficulties, peer count, whether the node is syncing |
| `get_block` | height or block ID | The block, its transactions and what it paid |
| `get_share` | share ID | The share |
| `get_account` | address | Spendable balance, nonce, the next nonce counting the pool, locked amounts with unlock heights |
| `get_share_window` | | The payout window, summed by miner |
| `get_transaction` | transaction ID | Whether it is in the pool, in a block, or unknown |
| `get_pool` | | The transactions in the pool |
| `submit_transaction` | Borsh encoding in hex | The transaction ID. Local address only |
| `get_mining_status` | | Hash rate, shares and blocks found, estimated payout. Local address only |
| `subscribe` | | Over WebSocket: new shares, new blocks and best-chain changes |

IDs are hex and addresses Bech32m. Amounts are decimal strings of
wisps. The node keeps no index by address: an app builds its own from
blocks. DECISIONS.md has the details: R31, R32, Q96 to Q99 and Q106 to Q112.

## The wallet

```
scarecrow-cli new-wallet
scarecrow-cli restore [--addresses <n>]
scarecrow-cli new-address
scarecrow-cli balance
scarecrow-cli send <address> <amount in straw>
scarecrow-cli history [--from <height>]
```

`new-wallet` shows a 24-word recovery phrase once. Write it down: it is
never stored, and it is the only way to restore the wallet. The wallet file,
`.scarecrow/testnet-wallet.dat` in the home directory unless `--wallet`
names another, is encrypted under a passphrase. The wallet talks to the node
at `http://127.0.0.1:28281` unless `--rpc` names another loopback address,
and reads the node's token from its data directory: give `--data-dir` if the
node has its own.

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
| `sc-wallet` | The recovery phrase, key derivation, the key file, transfers, and the `scarecrow-cli` binary |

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

The decoders are fuzzed apart from the other checks, because fuzzing needs
nightly Rust and `cargo-fuzz`:

```
ci/fuzz.sh [seconds per target]
```
