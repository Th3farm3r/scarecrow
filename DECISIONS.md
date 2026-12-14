# Decisions

This file records what was verified before coding, each decision taken where the
specification is silent or cannot be followed as written, and every open question
with the default in force until it is answered.

Entries are dated. All dates are UTC.

- [Part 1. Items verified before coding](#part-1-items-verified-before-coding)
- [Part 2. Decisions taken](#part-2-decisions-taken)
- [Part 3. Rulings from revision 2 of the specification](#part-3-rulings-from-revision-2-of-the-specification)
- [Part 4. Open questions](#part-4-open-questions)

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

Revision 2 of the specification approves this and names the thin FFI layer as
the choice.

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

Revision 2 of the specification approves this. Details the reference leaves to
the implementer are in R5 below.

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
- Sync also depends on old shares being available at all. See R4.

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

The specification names no CI service, and revision 2 rules that the repository
stays local. All checks live in `ci/check.sh`, which is what the specification
now means by passing tests. A GitHub Actions workflow that calls the script is
kept ready for the day a host is named.

### D5. Commit identity

Commits use the alias already configured in git on the build machine, and UTC
timestamps. Co-author and session-link trailers are left off every commit, as
revision 2 of the specification now requires. `ci/check.sh` checks that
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

### D8. Independent test vectors

Fixed vectors for encodings, IDs and addresses are computed by two short Python
scripts kept beside them. The scripts encode Borsh by hand, take SHA3-256 from
Python's standard library and implement Bech32m from the BIP-350 reference.
They share no code with the Rust implementation, so a vector that matches
checks the format itself and not just a round trip. Python is needed only to
regenerate the vectors.

### D9. A transaction is two structures in code

`Transaction` holds a `TransactionBody` and the signature. The body's Borsh
encoding is the signed message, and the transaction's encoding is the body
followed by the signature. The bytes are exactly the field order of the
specification. The split only stops the signed message and the encoding from
drifting apart.

## Part 3. Rulings from revision 2 of the specification

Revision 2 of the specification, dated 2026-12-14, answers the milestone 0
report. Everything in this part is settled and is now written into the
specification itself. It is kept here so the reasoning stays next to the
evidence.

### R1. RandomX release and binding

v1.2.3 at commit `12f2c2ff`, through a thin FFI layer in `sc-pow`. The build
patches the salt and fails if it cannot, and the node checks a known hash at
startup. Version 2 waits until it is audited and Monero runs it.

### R2. ML-DSA library

`aws-lc-rs` pinned to exactly 1.20.0, with RustCrypto `ml-dsa` as a test-only
cross-check.

### R3. LWMA-1 test cases

A small generator compiles the reference C++ unchanged. Its vectors for both
chains are committed, and the Rust code must match them exactly.

### R4. Share retention

A node never prunes a share that a best-chain block's payout depends on. All
other shares are pruned after 7 days. A new node can therefore always sync from
genesis, at a cost of about 3 MB of disk a day.

### R5. LWMA-1 details

- The starting difficulty (60,000 for blocks, 5,000 for shares) applies until
  the window is full.
- Uncles are not part of either difficulty window.
- For fork choice, each uncle adds its full difficulty to the chain that
  includes it.

Two details stay as defaults of this project, because the specification does
not mention them:

- The arithmetic follows the reference line by line, including its overflow
  branch and threshold, widened from 64-bit to 128-bit integers.
- The reference's optional step that zeroes low digits for readability is left
  out, in the generator as well as in the Rust code.

### R6. Timestamp limit: 60 seconds

A share header may be at most 60 seconds ahead of the node's clock, and must be
later than the median of the last 11 shares. Every block is a share, so this
one rule covers both chains. The earlier default of 360 seconds is withdrawn.

### R7. The reward lock lives in the host

Locked rewards are held in a lock ledger that only the host can write. It maps
an address and a day to a count of wisps. It lives in the same state tree as
the accounts, under its own key namespace, so `state_root` commits to both.

At height (D + 8) times 720 the host removes every bucket for day D and tells
the runtime to credit each amount. The runtime's interface is: apply a
transaction, credit an account, read an account. It never stores, reads or
releases a locked reward, and `Account` has no `locked` field. The earlier
default, in which the runtime stored and swept buckets, is withdrawn.

### R8. Shares, uncles and the payout window

- A share's `prev_block` may be any known valid block. It need not be the tip
  or on the best chain.
- An uncle of a share at height n has height n-1, n-2 or n-3.
- The payout window is 2,160 direct ancestors. Their uncles are paid on top.
- The genesis share has share height 0, no proof of work and the treasury
  address as its miner. It carries no weight in any payout window.

### R9. Encoding of keys and signatures

Keys and signatures are Borsh byte vectors, with lengths checked against the
scheme table.

### R10. Platform, network and hosting

- x86-64 Linux is the one supported platform.
- One binary serves one network. `--network testnet` is the only value phase 1
  accepts.
- The repository is pushed nowhere until a host is named.

## Part 4. Open questions

Each question states the default in force and the milestone it affects. None of
these changes a number or a rule that the specification states.

### Q11. What decoding rejects (milestone 1)

The specification says malformed bytes are rejected, without listing what
counts as malformed.

Default: decoding a structure fails on trailing bytes, on a truncated input, on
an uncle list longer than 3, and on a transaction longer than 8,192 bytes.
Borsh itself rejects an option tag other than 0 or 1. Rules about values, such
as an unknown version or a wrong chain ID, are separate named rule functions
and are not part of decoding.

Built at milestone 1 as described. The transaction limit also applies to a
transaction inside a block, so a block that carries an oversized transaction
does not decode. A property test confirms that whatever decodes also encodes
back to the same bytes, so each value has one encoding.

### Q12. Source of the ML-DSA known-answer tests (milestone 1)

`aws-lc-rs` ships no test vectors with its crate. Default: the tests use the
NIST ACVP vectors for ML-DSA-44 key generation and signature verification, and
the Project Wycheproof ML-DSA-44 verification vectors. Both sets run through
both libraries, and the two must agree on every vector. The files are listed in
`DEPENDENCIES.md`.

Result at milestone 1: 25 key generation vectors, 15 NIST verification vectors
and 180 Wycheproof vectors. Both libraries give the expected answer on all 220.
Two property tests also compare them on random seeds and on signatures with one
damaged byte, and found no disagreement.

### Q13. Signing randomness (milestone 1)

ML-DSA signing may be randomized or deterministic. Default: the library's
default, which is randomized. A transaction ID covers the signature, so signing
the same transfer twice gives two IDs. Only one can be included, because both
use the same nonce.

### Q19. Spelling of address text (milestone 1)

Bech32m allows an address to be written in upper case, and a decoder can accept
data bits that an encoder would never produce.

Default: only the exact text the encoder produces is accepted. An upper-case
address is rejected, as is one with the older Bech32 checksum. Each address then
has one spelling, which matters wherever text addresses are compared.

### Q14. Order of operations inside a block (milestone 2)

The specification does not say whether matured buckets are released before or
after the block's transactions.

Default: the host releases matured buckets first, then applies the transactions
in order, then credits the treasury and the lock ledger. A reward that matures
at height 5,760 can therefore be spent in block 5,760.

### Q15. Who checks the key and the signature (milestone 2)

A transaction is valid when its key hashes to the sender address and its
signature verifies. The host boundary puts signature checks outside the
runtime.

Default: the host checks both, using the key in the transaction or the one the
runtime returns from "read an account". The runtime checks the nonce, the
balance, the fee and the recipient. It then depends only on `sc-primitives` and
links no cryptography, which keeps it compiling to WASM.

### Q16. Block timestamps along the main chain (milestone 3)

The timestamp rule now constrains a share against its own share ancestors.
Because a share may name any known valid block as `prev_block`, a block's
timestamp can be earlier than its parent block's.

Default: no extra block rule. The LWMA-1 reference already handles
out-of-order timestamps by treating such a block as one second after the
previous one.

### Q17. How `tx_root` is built (milestone 4)

The specification names a Merkle root of the transaction IDs without defining
the tree.

Default: the tree of RFC 6962 with SHA3-256, including its 0x00 leaf prefix and
0x01 node prefix. It needs no duplicated leaves, which avoids a known way to
forge two transaction lists with one root. An empty list gives the hash of the
empty input.

### Q18. Where the genesis note is stored (milestone 4)

The genesis block has "a short text note", but no structure has a field for it.

Default: the genesis candidate's `prev_block` is the SHA3-256 hash of the note.
Its `prev_share` is 32 zero bytes.
