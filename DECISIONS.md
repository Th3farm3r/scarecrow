# Decisions

This file records what was verified before coding, each decision taken where the
specification is silent or cannot be followed as written, and every open question
with the default in force until it is answered.

Entries are dated. All dates are UTC.

- [Part 1. Items verified before coding](#part-1-items-verified-before-coding)
- [Part 2. Decisions taken](#part-2-decisions-taken)
- [Part 3. Open questions on the specification](#part-3-open-questions-on-the-specification)

## Part 1. Items verified before coding

Checked on 2026-12-14 against primary sources: the upstream repositories, the
crates.io registry, and builds run locally.

### V1. RandomX release: v1.2.3

**Finding.** Monero runs the v1 line, and v2 has no audit of its own. The
specification's rule therefore selects **v1.2.3**
(commit `12f2c2ffe2108d6cf54c391fee33c8bc3646cdab`).

Evidence:

- The official repository lists v2.0 (2026-03-25), v2.0.1 (2026-05-10), v1.2.2
  (2026-05-10) and v1.2.3 (2026-07-17). v1.2.3 is the release marked latest.
- Monero pins `external/randomx` to the v1.2.3 commit on both `master` and
  `release-v0.18`. Its newest release is v0.18.5.5 (2026-12-07).
- Monero's change to adopt v2, pull request 10038 ("support RandomX V2 and
  commitments in v17"), is still open. It needs a hard fork that has no date.
- The RandomX README lists four audits, all from 2019 and all of v1. The
  `audits` directory holds those four reports and nothing newer.

**Risk to watch.** `master` is 44 commits ahead of v1.2.3 and the two have
diverged, so several fixes exist in no v1 tag. Most concern the ARM64, RISC-V
and PPC64 JIT compilers. Three touch x86-64 as well: JIT page protection errors
being ignored (#359), undefined behaviour in the portable `smulh` (#362), and a
crash when hardware AES is requested on a CPU without it (#369). Default: stay
on the v1.2.3 tag, treat x86-64 Linux as the only supported platform for the
test network, and move to a v1.2.4 if one is tagged.

### V2. Changing only the Argon salt is supported

**Finding.** Yes. `doc/configuration.md` at v1.2.3 lists `RANDOMX_ARGON_SALT`
with the permitted values "a string of at least 8 characters" and the note
"Every implementation should choose a unique salt value." `ScarecrowTestRX` is
15 characters.

Two consequences:

- The salt is a compile-time constant in `src/configuration.h`. It cannot be set
  through the library's API, so the library must be built from patched source.
- One binary therefore serves one network. `--network testnet` is the only value
  phase 1 accepts. A main network with its own salt needs its own build.

Checked locally: v1.2.3 with only the salt line changed builds cleanly. Its test
binary passes 75 tests and skips the ones tied to the default configuration.
The hashes differ from the default build, as expected. New vectors for the
changed salt are recorded at milestone 3.

### V3. Rust binding: write a thin FFI layer

**Finding.** A maintained binding does track the chosen release, but it cannot
set the salt safely, so `sc-pow` gets its own thin FFI layer.

- `randomx-rs` 1.6.0 (2026-08-25, BSD-3-Clause) vendors RandomX at the v1.2.3
  commit. The other bindings on crates.io were last updated in 2025 or earlier.
- `randomx-rs` builds its vendored source unchanged. The only way to change the
  salt is to point its `RANDOMX_DIR` environment variable at a patched copy.
  A build that forgets the variable silently produces the default salt, which
  is a consensus fault that nothing would report.
- It also builds with `-march=native`, so its binaries are not portable between
  CPUs.

**Decision.** `sc-pow` vendors RandomX v1.2.3 as a git submodule pinned to the
commit above. Its build script copies the source to the build directory, replaces
the salt line, and fails the build if the expected original line is not found.
The FFI surface is about ten functions. A startup self-test hashes a fixed input
and compares it with the recorded vector, so a wrong salt cannot go unnoticed.

This departs from "use an existing Rust binding if one is maintained". The
alternative is a fork of `randomx-rs` carrying the same patch.

### V4. ML-DSA-44 library: aws-lc-rs, with a pure-Rust cross-check

**Finding.** No candidate has an independent audit of its ML-DSA code that could
be confirmed. Two candidates support context strings and are actively
maintained.

| Library | Version | Maintained | Audit | Context strings |
| --- | --- | --- | --- | --- |
| `aws-lc-rs` | 1.20.0 (2026-12-12) | Yes, by the AWS-LC team | None confirmed for ML-DSA. NIST lists algorithm validation test results for ML-DSA on AWS-LC builds, which is not an audit. | Yes, but only behind the `unstable` feature, which carries no semver guarantee |
| RustCrypto `ml-dsa` | 0.1.3 (2026-12-09) | Yes | None. Its README says it "has never been independently audited". | Yes, in the stable API |
| `fips204` | 0.5.1 (2026-12-13) | Yes | None found | Yes |
| `libcrux-ml-dsa` | 0.0.13 (2026-12-09) | Yes | Parts are formally verified. Still at 0.0.x. | Not checked |

RustCrypto `ml-dsa` has two advisories, both fixed before 0.1.0: a timing side
channel in signing (RUSTSEC-2025-0144) and a verification bug that accepted
signatures with repeated hint indices (CVE-2026-24850). The second is the kind
of fault that splits a chain, because two libraries disagree on one signature.

**Decision.** Consensus uses `aws-lc-rs`, pinned to exactly 1.20.0 with the
`unstable` feature, wrapped in one file of `sc-crypto` behind the scheme table.
It is the most widely deployed and best resourced of the candidates. The exact
pin answers the missing semver guarantee: nothing changes until the pin is
moved on purpose.

RustCrypto `ml-dsa` 0.1.3 is a test-only dependency. A differential test checks
that both libraries accept and reject the same signatures. This costs one test
file and guards the one place where a library bug becomes a chain split.

Checked locally with both libraries:

- The same 32-byte seed gives the same 1,312-byte public key in each.
- A 2,420-byte signature made by `aws-lc-rs` with the context `scarecrow/tx/v1`
  verifies in both.
- The same signature fails in both under a different context, and fails under
  an empty context.

The `fips` feature of `aws-lc-rs` must stay off. The FIPS module rejects
non-empty context strings.

### V5. Merkle tree crate: jmt

**Finding.** `jmt` 0.12.0 is maintained, slowly, and its licence is compatible.

- Licence: Apache-2.0. A dependency under Apache-2.0 is compatible with code
  offered under MIT or Apache-2.0. Binary releases must carry its notice.
- Activity: 0.12.0 was prepared in May 2025. The last commit is from 2026-01-07.
  The repository is not archived and has 14 open issues.
- The alternative named in the specification, a sparse Merkle tree, has no
  better option: the `sparse-merkle-tree` crate was last updated in 2022.

**Decision.** Use `jmt` 0.12.0 with default features off and SHA3-256 as its
hasher. The tree lives in the host (`sc-chain`), not in `sc-runtime`. The
runtime reads and writes accounts through a small trait, so it stays free of
storage code and keeps compiling to WASM.

### V6. LWMA-1 reference: published code, no published test cases

**Finding.** The reference is the "LWMA-1" section of issue 3, "LWMA difficulty
algorithm", in the `zawy12/difficulty-algorithms` repository on GitHub. It is
C++ under the MIT licence. The repository holds a simulator but **no test
vectors**, so "reference test cases ported" cannot be done as written.

**Decision.** At milestone 3 the reference C++ function is compiled unchanged
by a small generator, which writes vectors for both parameter sets (window 60 at
120 seconds, window 120 at 10 seconds). The vectors cover steady state, hash
rate jumps, out-of-order timestamps, the six-target clamp and the lower bound
on the weighted sum. The generator and its output are committed, and the Rust
code must match every vector exactly.

Details the reference leaves to the implementer are listed as Q5 below.

### V7. Light-mode verification time: sync is practical

**Finding.** One light-mode verification takes about 12.4 ms with the JIT
compiler. Share verification does not make sync impractical on the test network.

Measured with RandomX v1.2.3 built with the Scarecrow salt, hardware AES, on a
6-core 3.4 GHz x86-64 server CPU from 2019:

| Mode | Time per hash |
| --- | --- |
| Light, JIT, 1 thread | 12.4 ms |
| Light, JIT with W^X, 1 thread | 12.4 ms |
| Light, JIT, 4 threads | 3.9 ms effective |
| Light, interpreter, 1 thread | 225 ms |
| Cache setup, once per key | 0.5 s |

The chain produces 8,640 shares a day, and blocks are a subset of them.

| Chain age | Shares | 1 thread | 4 threads |
| --- | --- | --- | --- |
| 1 day | 8,640 | 1.8 minutes | 33 seconds |
| 7 days | 60,480 | 12.4 minutes | 3.9 minutes |
| 1 year | 3,153,600 | 10.8 hours | 3.4 hours |

Notes:

- An ordinary desktop is likely 1.5 to 2 times slower than this machine.
- The cost grows in a straight line with chain age and is dominated by shares,
  which outnumber blocks 12 to 1. A main network will need a way to skip old
  share proofs. Finality checkpoints in phase 2 are the natural place.
- Verification needs the JIT compiler. The interpreter is 18 times slower, which
  is 32 minutes for each day of chain.
- Sync also depends on old shares being available at all. See Q2.

## Part 2. Decisions taken

### D1. Toolchain and edition

Rust is pinned to 1.100.1 in `rust-toolchain.toml`, with edition 2024. A pinned
compiler keeps builds repeatable.

### D2. Where `unsafe` may appear

Every crate except `sc-pow` carries `#![forbid(unsafe_code)]`. `sc-pow` denies
it at the crate root and will allow it on the one FFI module. `ci/check.sh`
fails if the word appears as code anywhere else.

### D3. No floating point

Clippy's `float_arithmetic` and `float_cmp` lints are denied across the
workspace. Display code outside consensus, such as a hash rate figure, must
allow the lint at the one place it is needed.

### D4. Continuous integration

The specification does not name a CI service, and the repository has no remote
yet. All checks live in `ci/check.sh`, which any service can run. A GitHub
Actions workflow that calls the script is included as the default. Until a
remote exists, "CI passes" means the script passes locally.

### D5. Commit identity

Commits use the alias already configured in git on the build machine, and UTC
timestamps. The coding agent's usual commit trailers are left out, because they
add an email address and a link to a private session. `ci/check.sh` checks that
tracked files hold no home directory paths or email addresses, and that every
commit carries the alias domain and a UTC timestamp.

### D6. Licence files

`LICENSE-MIT` names "The Scarecrow developers" as the copyright holder.
`LICENSE-APACHE` is the unmodified Apache-2.0 text.

### D7. Local paths in binaries

Rust embeds source paths in panic messages, and C code can embed them through
`__FILE__`. Cargo's `trim-paths` profile option would remove them but is not
stable in 1.100.1. Release builds will go through a script that passes
`--remap-path-prefix` and `-ffile-prefix-map`, and CI will search the binaries
for paths. This is built at milestone 7, before any binary is published.

## Part 3. Open questions on the specification

Each question states the default in force. Defaults marked **needs an answer**
change the specification and are not coded until confirmed.

### Q1. Share timestamp limit (milestone 4)

The specification allows share timestamps up to 360 seconds ahead of the clock.
The LWMA-1 reference recommends a limit of window times target divided by 20.
That is 360 seconds for blocks, matching the specification, but 60 seconds for
shares. A share is also a block's timestamp, so the two limits interact.

Default: 360 seconds for both, as specified. The reference clamps each solve
time to six targets, which bounds the effect of one forward-dated share to
about 8% of share difficulty.

### Q2. Share retention and sync from genesis (milestone 5). Needs an answer.

The sync procedure fetches the shares in every block's payout window, and a
block's own share can only be validated with its ancestors. The specification
also says nodes keep 7 days of shares. Once the chain is older than 7 days, no
peer could serve the shares a new node needs, and sync from genesis would fail.
The acceptance test runs for exactly 7 days, so it sits on that edge.

Proposed default: never prune a share that is an ancestor or an uncle of a
share belonging to a block on the best main chain. The 7-day limit applies only
to shares outside that set. The cost is about 3 MB of disk a day.

### Q3. Which `prev_block` a share may name (milestone 4)

Share rule 5 says the candidate names "a known main-chain block". If that meant
the current best chain, a share's validity would change with each node's view
and with every reorganization.

Default: `prev_block` must be a known valid block, with the height and
difficulty that follow from it. It need not be the tip or on the best chain. A
share built on a stale block stays a valid share and keeps its weight. This is
the same exposure as the known block-withholding limitation.

### Q4. Uncle depth (milestone 4)

The constants say uncles come "from the last 3 levels". Share rule 4 says an
uncle's parent "is one of the last 3 ancestors". Read literally, the second
allows a sibling at the including share's own height and reaches only two
levels back.

Default: an uncle of a share at height n has height n-1, n-2 or n-3. Its parent
is then the including share's ancestor at height n-2, n-3 or n-4.

### Q5. LWMA-1 details (milestone 3)

Defaults:

- The arithmetic follows the reference line by line, including its
  overflow branch and threshold, widened from 64-bit to 128-bit integers.
  Results equal the reference for every input the reference can represent.
- The reference's optional step that zeroes low digits for readability is left
  out.
- The starting difficulty (60,000 for blocks, 5,000 for shares) applies while
  the parent's height is below the window size. LWMA-1 applies from then on.
- On the share chain, the window is the share's direct ancestors. Uncles do not
  enter the difficulty calculation.
- For fork choice, an uncle adds its full difficulty to the chain that includes
  it. The 80% and 20% split decides who is paid, not how much work is counted.

### Q6. Where the reward lock lives (milestone 2)

The build order puts the reward lock in the runtime milestone. The host
boundary says the reward lock lives outside `sc-runtime`.

Default: the host decides the bucket day and the height at which buckets
mature, using constants from `sc-primitives`, and passes both to the runtime.
The runtime stores the buckets and sweeps them when told the current height. It
holds no lock arithmetic of its own. Sweeping on a read changes only the value
returned. Stored state changes only when a block writes the account, so the
state root stays deterministic.

### Q7. Uncles and the payout window (milestone 4)

Default: the window is the 2,160 direct ancestors ending at the parent of the
block's own share. Uncles included by those shares are paid on top and do not
count toward the 2,160.

### Q8. The genesis share (milestone 4)

Default: the genesis block's share header is the share at height 0 and the root
of the share chain. It carries no proof of work. Its parent and uncle fields
are empty, and its miner is the treasury address, which earns nothing because
the genesis reward is zero.

### Q9. Encoding of keys and signatures (milestone 1)

Default: `public_key` is a Borsh optional byte vector and `signature` is a
Borsh byte vector. Lengths are checked against the scheme table (1,312 and
2,420 bytes for scheme 0x01). A later scheme with other sizes then needs no
change of format. The signed message is the Borsh encoding of the fields from
`version` to `public_key`. The transaction ID is the hash of the full encoding,
signature included.

### Q10. Where the repository is hosted (milestone 0)

No remote is configured, so nothing has been pushed. The choice of host affects
the anonymity rule, because a hosting account is an identity. Default: local
only until a host is named.
