# Measurements

## A node's memory and CPU with real RandomX (2026-12-15)

R29 in DECISIONS.md asks for one node's peak memory and CPU, with real
RandomX, while it follows local miners for an hour and while a new node
syncs from genesis. The seed servers are sized from these figures.

### How

`crates/sc-node/examples/measure.rs` runs two mining nodes in one process,
each mining with 2 threads in RandomX fast mode, on the loopback address.
It starts `scarecrowd` (release build) as a separate process that follows
them for an hour, then a second `scarecrowd` with an empty data directory
that syncs their chain from genesis while mining goes on. It reads each
`scarecrowd`'s peak resident memory (VmHWM) and CPU time from `/proc` every
two seconds. Each `scarecrowd` checks proof of work on 4 worker threads,
half the cores of the machine up to the limit of four.

Machine: Intel Xeon E-2236, 6 cores, 12 threads, 32 GB. The full test
suite ran on the same machine for the last ten minutes of the hour; that
slows the miners but does not change the CPU time a process is charged.

```
cargo build --release -p sc-node --bin scarecrowd --example measure
target/release/examples/measure --scarecrowd target/release/scarecrowd \
    --minutes 60 --threads 2
```

### Figures

| | Following for an hour | Syncing from genesis |
| --- | --- | --- |
| Time | 3,600 s | 6 s |
| Peak memory | 275 MB | 278 MB |
| Memory at the end | 275 MB | 277 MB |
| CPU time | 12 s | 13 s |
| Mean CPU | 0.3 % of one core | 225 % of one core |
| Peak CPU over 2 s | 23 % of one core | 241 % of one core |
| Peak CPU over a minute | 2 % of one core | — |

The miners made 71 blocks and 398 shares in the hour, about 1,500 hashes a
second between them. That is more than twice the target of 30 blocks an
hour: the chain starts at the starting difficulties and LWMA-1 was still
raising them.

### What the figures say

- **Memory is the RandomX cache.** 256 MB of the 275 MB is the light-mode
  cache for the one key in use. Memory did not grow over the hour. Each
  RandomX key lasts 2,048 blocks, and around a key change a node holds two
  caches, so expect about 550 MB then. The state in this run held only two
  accounts; a busy chain adds to it.
- **Following costs almost nothing.** One share every few seconds is one
  hash of about 12 ms, plus the rules and a database write.
- **Sync is bound by the hashes.** The new node checked 469 shares and
  blocks in 13 s of CPU, start-up included: at most 28 ms each, and about
  12 ms of that is the hash itself. With 4 workers it used 2.3 cores.
- **A longer sync scales with the chain.** Every block from genesis is
  hashed once, and every share of the last week. After a year at the target
  rate, that is about 263,000 blocks and 60,000 shares: at 12 to 28 ms
  each, one to two and a half hours of CPU, or 20 to 40 minutes on 4
  cores. This is an estimate from the figures above, not a measurement.

### Seed servers

A seed server gets 2 GB of memory and 2 cores (R34 in DECISIONS.md). These
figures alone would fit in 1 GB; the rest leaves room for the chain to grow
over the test network's life. The second core keeps it answering while new nodes sync from it; the node never checks proof of work
on its networking thread. Disk use was not measured here, and the chain of
one hour is too short to show its growth.
