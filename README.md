# Scarecrow

> **The test network starts on 24 December 2026 at 16:39 UTC.** Its straw has no
> value and will be wiped. Do not buy it from anyone.

Scarecrow is an experimental proof-of-work blockchain. This repository holds
phase 1: a public test network with RandomX mining, a built-in share-chain pool
and post-quantum accounts signed with ML-DSA-87.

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
- signed releases that anyone can rebuild byte for byte;
- fuzz targets for every decoder of what peers send, and dependency audits.

The test network has no value and may be reset. [SECURITY.md](SECURITY.md)
says how to report a problem.

## Getting a release

Releases are for x86-64 Linux and Windows:
`scarecrow-<version>-linux-x86_64.tar.gz`,
`scarecrow-<version>-windows-x86_64.zip`, `SHA256SUMS`, which names every file
of the release, and its signature, `SHA256SUMS.sig`. Each archive holds
`scarecrowd`, `scarecrow-cli` and `scarecrow-release`, with `.exe` on Windows.
On other systems, [build from source](#building).

`release/build-windows.sh` makes the Windows archive, and GitHub Actions runs
it for each commit. It builds in `C:\scarecrow-build`. No other folder on `C:`
may begin with "scarec": Windows numbers such folders in their short names,
which end up in the programs and change their bytes. `release/list.sh` joins
the lists of both builds into the one `SHA256SUMS` that is signed (Q162).

### Verifying it

The checksums are signed with SLH-DSA-SHA2-128s (FIPS 205). The public key is

```
f963574d19af7a991b276ad858e82902ef9d4ecf49b90a7e2c1fb6ea086000a1
```

It is also in `release/scarecrow-release.pub` and on
<https://donotbuystraw.com>. Compare them: they must all be the same.

```
scarecrow-release verify release/scarecrow-release.pub SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
```

On Windows, in PowerShell, in the folder of the downloads:

```
Expand-Archive scarecrow-<version>-windows-x86_64.zip .
echo f963574d19af7a991b276ad858e82902ef9d4ecf49b90a7e2c1fb6ea086000a1 > scarecrow-release.pub
.\scarecrow-<version>-windows-x86_64\scarecrow-release.exe verify scarecrow-release.pub SHA256SUMS
Get-FileHash scarecrow-<version>-windows-x86_64.zip
```

The last line's checksum must be the one beside the file's name in
`SHA256SUMS`. Large and small letters are the same.

The first time, build the verifier from this repository rather than take it
from the archive you are checking. It needs no RandomX and no CMake:

```
cargo run --locked --release -p sc-release -- verify release/scarecrow-release.pub <path>/SHA256SUMS
```

### Building it again

Anyone can rebuild a release and get the same bytes. It takes podman or
docker on an x86-64 machine:

```
git checkout v<version>
git submodule update --init
release/build.sh
sha256sum --check --ignore-missing <path of the release>/SHA256SUMS
```

Run the last line in `target/release-files`, where the build leaves its
files. `OK` means your build and the published one are the same. The build
uses committed files only, in a container image pinned by its digest, with
the Rust and CMake versions pinned and every local path replaced.

## Running a node

```
scarecrowd
```

The node finds the network through its two public seeds, downloads the chain
and follows it. `scarecrow-cli` shows a balance once it has caught up.
[docs/running-a-node.md](docs/running-a-node.md) covers running it as a
service.

```
scarecrowd --network testnet --data-dir <path> --seed /ip4/<address>/tcp/28280
```

`--network testnet` is the only network. `--data-dir` defaults to
`.scarecrow/testnet` in the home directory. `--seed` may be given more than
once, and replaces the public seeds. The node listens for peers on TCP port 28280 on every IPv4 interface;
`--listen <ip:port>`, which may be repeated, chooses other addresses, such
as `--listen [::]:28280` for IPv6. A node that listens on one address of a
machine also opens its connections from it. It keeps at most 8 outbound and 64
inbound connections, with one outbound slot for a peer it was connected to
earlier. It checks proof of work on half the cores, at most four, and logs to
standard error.

### Mining

```
scarecrowd --mine --address <address> [--threads <n>] [--mine-alone]
```

The miner uses RandomX's fast mode, which needs about 2.5 GB of free memory, and by
default half the cores. The node does not start if the machine has less
memory free, or fewer cores than `--threads`, as `start_mining` refuses
then. Rewards go to `--address`, which must be an address
the wallet can sign for. They unlock after the lock period, and can be spent
from the block after the one that unlocks them: `scarecrow-cli balance` shows
both heights. The RPC's `start_mining` and `stop_mining` switch the miner while
the node runs. Before the network starts, a miner that is switched on
waits: it computes nothing, builds its dataset three minutes ahead, and
begins once a share can count, 59 seconds before the genesis time.

After the start, the miner works only with the network, because shares
mined without it are lost when the node meets the real chain:

- It begins once the node has a peer on its network and has caught up once.
  A node of another release or genesis connects, but is not such a peer.
- With no peer for 2 minutes it pauses, and goes on by itself once a peer is
  back and the node has caught up again.
- No single peer can hold it back. A peer that claims a heavier chain
  counts only until asking it brings nothing new. And if no new block
  arrives for 10 minutes while the node catches up, the miner begins
  anyway, and says so.
- `--mine-alone` lets the miner, started by `--mine` or over the RPC, work
  without peers, for private networks and tests.

The node says what goes on. At the start it logs its version and the genesis
it belongs to, with the genesis time and note. With no peer on its network
after 30 seconds it warns: "Not connected to the network. Check that this is
the newest release and that port 28280 may go out." While it mines, it logs
one line a minute: peers, height and shares found, or why it waits.

A change of the rules is announced with a height, and needs a newer release by
then. A node without it stops at that height. Once the chain of the new rules
has been 6 blocks ahead of its own for 30 minutes, it logs "The network has
moved on to rules this version doesn't know. Get the newest release." every 10
minutes. Once it has been 30 blocks ahead for 2 hours, the miner waits.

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

`--check-every-hash` makes a new node check the proof of work of the whole
chain. Without it, the node takes the work below one block as checked, which
the release names, and checks every other rule all the same. A node that others
catch up from should be given it.

Every address refuses a request whose Host header it does not serve: a
loopback address serves loopback names, and a certificate adds the names it
is for. A reverse proxy in front of a loopback address must send a loopback
Host header. The public address holds at most 256 WebSockets, and 8 from one
IP address.

| Method | Parameters | Returns |
| --- | --- | --- |
| `get_info` | | Best block and share, their difficulties, the number of peers on this network and how many say they run each version (`peer_versions`), whether the node is syncing. Also whether the clock seems slow, whether the network has moved on to rules this version does not know (`outdated`), or may have (`maybe_outdated`), the RandomX mode in use, and whether the machine has the memory to mine |
| `get_block` | height or block ID | The block, its transactions and what it paid |
| `get_share` | share ID | The share |
| `get_account` | address | Spendable balance, nonce, the next nonce counting the pool, locked amounts with unlock heights |
| `get_share_window` | | The payout window, summed by miner |
| `get_transaction` | transaction ID | Whether it is in the pool, in a block, or unknown |
| `get_pool` | page, from 0 (default 0) | Up to 500 transactions of the pool, the highest fee per byte first: ID, sender, recipient, amount, fee and size. Also how many there are, and how many pages |
| `submit_transaction` | Borsh encoding in hex | The transaction ID. Local address only |
| `get_mining_status` | | Hash rate, shares and blocks found, estimated payout, why the miner ended if it failed, `begins_at` while it waits for the network to start, and `waits_for`, `peers`, `catching_up` or `outdated`, while it waits for the network after the start. Local address only |
| `start_mining` | address, threads | Mines to the address, in place of any other miner of the node, and returns the mining status. Local address only |
| `stop_mining` | | Stops mining, and returns the mining status. Local address only |
| `get_peers` | | The connected peers: peer ID, address, which side called, seed or not, program, block height, answer time, bytes a second each way, connected since, offences. Local address only |
| `get_bans` | | The bans in force: what each covers, whether it was by hand, when it ends. Local address only |
| `ban_peer` | peer ID | Bans a connected peer and its address for a day, by hand. Local address only |
| `lift_ban` | a ban as `get_bans` names it | Lifts it. Local address only |
| `disconnect_peer` | peer ID | Closes the connection; the peer may come back. Local address only |
| `get_traffic` | | Bytes each way: a second now, since the start, and by quarter hour for two days, on the wire and by kind (shares, blocks, transfers, catching up). Also the upload limit. Local address only |
| `set_upload_limit` | bytes a second, 0 for none | Limits the answers to other nodes' requests, shared fairly between them. Gossip and the node's own shares and blocks are not held back. Local address only |
| `get_window_at` | share height | The payout window, summed by miner, as it was at that height of the best share chain. Local address only |
| `get_block_list` | from, to | At most 1,000 blocks of the best chain: height, ID, time, share height, finder, number of transfers. Local address only |
| `subscribe` | | Over WebSocket: new shares, new blocks and best-chain changes |

IDs are hex and addresses Bech32m. Amounts, in wisps, and the nonces of
shares are decimal strings. The node keeps no index by address: an app builds its own from
blocks. DECISIONS.md has the details: R31, R32, R35 to R37, Q96 to Q99, Q106 to Q112, Q113 to Q115 and Q141.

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
never stored, and it is the only way to restore the wallet. `restore` asks
for it; on a terminal the words do not show as they are typed, as a
passphrase does not. The wallet file,
`.scarecrow/testnet-wallet.dat` in the home directory unless `--wallet`
names another, is encrypted under a passphrase of at least 8 characters.
The wallet talks to the node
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
| `sc-release` | The `scarecrow-release` binary, which signs and verifies the checksums of releases |

`release/` holds the scripts that build a release, and `docs/` the guide to
running a node and its service files.

## Building

RandomX is a git submodule. After cloning, fetch it:

```
git submodule update --init
```

Building needs a C and C++ compiler and CMake. Rust comes from
[rustup](https://rustup.rs), in the version `rust-toolchain.toml` pins. Then:

```
cargo build --locked --release
```

The programs are in `target/release`. The build script of `sc-pow`
builds RandomX with one line changed, the Argon salt, and fails if it cannot
make that change.

## Checks

Run every check that CI runs:

```
ci/check.sh
```

It also searches the whole history for home directories, email addresses and
the addresses of real machines, with `ci/scan-history.sh`.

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
