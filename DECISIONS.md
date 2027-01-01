# Decisions

This file records what was verified before coding, each decision taken where the
specification is silent or cannot be followed as written, and every open question
with the default in force until it is answered.

Entries are dated. All dates are UTC.

- [Part 1. Items verified before coding](#part-1-items-verified-before-coding)
- [Part 2. Decisions taken](#part-2-decisions-taken)
- [Part 3. Rulings from revision 2 of the specification](#part-3-rulings-from-revision-2-of-the-specification)
- [Part 4. Rulings from revision 3 of the specification](#part-4-rulings-from-revision-3-of-the-specification)
- [Part 5. Rulings from revision 4 of the specification](#part-5-rulings-from-revision-4-of-the-specification)
- [Part 6. Questions settled by revision 4](#part-6-questions-settled-by-revision-4)
- [Part 7. Rulings from revision 5 of the specification](#part-7-rulings-from-revision-5-of-the-specification)
- [Part 8. Questions settled by revision 5](#part-8-questions-settled-by-revision-5)
- [Part 9. Rulings from revision 6 of the specification](#part-9-rulings-from-revision-6-of-the-specification)
- [Part 10. Questions settled by revision 6](#part-10-questions-settled-by-revision-6)
- [Part 11. Rulings from revision 7 of the specification](#part-11-rulings-from-revision-7-of-the-specification)
- [Part 12. Questions settled by revision 7](#part-12-questions-settled-by-revision-7)
- [Part 13. Rulings from revision 9 of the specification](#part-13-rulings-from-revision-9-of-the-specification)
- [Part 14. Questions settled by revision 9](#part-14-questions-settled-by-revision-9)
- [Part 15. Rulings from revision 10 of the specification](#part-15-rulings-from-revision-10-of-the-specification)
- [Part 16. Questions settled by revision 10](#part-16-questions-settled-by-revision-10)
- [Part 17. Rulings from revision 12 of the specification](#part-17-rulings-from-revision-12-of-the-specification)
- [Part 18. Questions settled by revision 12](#part-18-questions-settled-by-revision-12)
- [Part 19. Rulings from revision 13 of the specification](#part-19-rulings-from-revision-13-of-the-specification)
- [Part 20. Questions settled by revision 13](#part-20-questions-settled-by-revision-13)
- [Part 21. Open questions](#part-21-open-questions)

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
binary passes 75 tests and skips 18 that are tied to the upstream salt. The
hashes differ from the default build, as expected.

Corrected at milestone 3: the test binary does not end cleanly with a changed
salt. After those 93 tests it stops at test 94, "Preserve rounding mode", which
compares a hash with the upstream-salt answer but is not skipped when the salt
differs. That is an oversight in the upstream test, not a fault in the library.
The milestone 0 note above left it out. See Q40.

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
commit above, at `crates/sc-pow/vendor/RandomX`. Its build script copies the source to the build directory, replaces
the salt line, and fails the build if the expected original line is not found.
The FFI surface is about ten functions. A startup self-test hashes a fixed input
and compares it with the recorded vector, so a wrong salt cannot go unnoticed.

Revision 2 of the specification approves this and names the thin FFI layer as
the choice.

### V4. ML-DSA-44 library: aws-lc-rs, with a pure-Rust cross-check

The accounts use ML-DSA-87 since 2026-12-17, with the same two libraries. See
Q135.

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

Since 2026-12-17 there is a second place, the Windows module of
`sc-private-file` (Q127). Since 2026-12-19 there is a third, its Linux module,
with the one call that lowers a thread's priority for the extra workers that
check proof of work while a node catches up (Q142, Q144); the Windows module
does the same with its own call.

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
- The reference's optional step that zeroes low digits for readability was to
  be left out, in the generator as well as in the Rust code. **Withdrawn at
  milestone 3.** The step is inside the reference function, so leaving it out
  means editing the reference, and the specification says the reference is
  compiled unchanged and matched exactly. The step is now in. See Q34.

### R6. Timestamp limit: 60 seconds

A share header may be at most 60 seconds ahead of the node's clock, and must be
later than the median of the last 11 shares. Every block is a share, so this
one rule covers both chains. The earlier default of 360 seconds is withdrawn.

### R7. The reward lock lives in the host

Locked rewards are held in a lock ledger that only the host can write. It maps
an address and a day to a count of wisps. It lives in the same state tree as
the accounts, under its own key namespace, so `state_root` commits to both.

At height (D + 8) times 720 the host removes every bucket for day D and adds
each amount to its account's balance. The runtime never stores, reads or
releases a locked reward. The earlier default, in which the runtime stored and
swept buckets, is withdrawn. Revision 3 narrows the runtime further. See R11
and R12.

### R8. Shares, uncles and the payout window

- A share's `prev_block` may be any known valid block. It need not be the tip
  or on the best chain. (Narrowed by R26, then by Q149: the newest block on
  the share's own chain.)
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

## Part 4. Rulings from revision 3 of the specification

Revision 3 of the specification, dated 2026-12-14, answers the milestone 1
report. Everything in this part is settled and is now written into the
specification itself.

### R11. The host owns who may act

The host owns the signature check, the stored public key and the nonce. They
live in an authentication record for each address, created at the first spend,
which the runtime cannot read or write. An account is a balance and nothing
else, and balances are the only state the runtime owns. The state tree holds
three namespaces: balances, authentication records and the lock ledger.

The earlier default, in which the runtime checked the nonce, is withdrawn.

### R12. The runtime returns balance changes and writes nothing

`sc-runtime` exposes one pure function. Given a transaction body, the balances
it touches and the current settings, it returns a rejection or a list of
balance changes. The host applies the changes only if all of these hold:

- no balance but the sender's falls,
- the sender's falls by no more than the amount plus the fee,
- the changes sum to zero with the fee pool counted,
- no balance goes negative.

Otherwise the transaction is invalid. A later runtime written by the AI then
cannot replay a transaction, swap a key or take coins from anyone but the
sender.

### R13. Order inside a block

The host releases the buckets that mature at this height, then the transactions
are applied in the order listed, then the host credits the block's rewards. A
reward that matures at height 5,760 can be spent in block 5,760.

### R14. Decoding, vectors, signing and address text

- Decoding rejects trailing bytes, truncated input, a fourth uncle and an
  oversized transaction. Rules about values are separate rule functions.
- The ML-DSA-44 known-answer tests are the NIST ACVP and Project Wycheproof
  vectors, run through both libraries. At milestone 1 both gave the expected
  answer on all 220 vectors, and two property tests found no disagreement.
- Signing is randomized. Signing one transfer twice gives two IDs, and the
  nonce lets only one of them into the chain.
- Only the exact lower-case address text the encoder produces is accepted.

### R15. Block timestamps, `tx_root` and the genesis note

- A block's timestamp may be earlier than its parent block's. There is no extra
  block timestamp rule, because LWMA-1 handles out-of-order timestamps.
- `tx_root` is the RFC 6962 Merkle root of the transaction IDs with SHA3-256.
  An empty list gives the hash of the empty input.
- The genesis candidate's `prev_block` is the SHA3-256 hash of the genesis
  note.

## Part 5. Rulings from revision 4 of the specification

Revision 4 of the specification, dated 2026-12-14, answers the milestone 2
report. Everything in this part is settled and is now written into the
specification itself.

### R16. Each kind of transaction has an exact-effect rule in the host

The finding logged as Q28 was right: the four general rules stop a runtime
taking coins it should not, but they let it send a signed payment to the wrong
address. A signature authorizes one exact outcome, so the host enforces that
outcome.

- The four general rules stay as a backstop for every kind of transaction.
- For a transfer, after the changes are summed per address, the sender loses
  exactly the amount plus the fee and the named recipient gains exactly the
  amount. When they are the same address, the net change is exactly minus the
  fee.
- A new kind of transaction needs its own rule, which means a host release.
  The runtime decides whether a transaction is acceptable, and never where its
  coins go.

### R17. The thirteen defaults of milestone 2 stand

Q20 to Q32 stand as taken. They are kept below as the record of what was
decided and why. Three are restated in the specification because later
milestones lean on them: a zero entry is never stored and authentication
records are never removed (Q25), the runtime's output does not name the fee
pool and sums to exactly minus the fee (Q27), and reward crediting belongs to
`sc-chain` (Q31).

## Part 6. Questions settled by revision 4

Each of these was logged at milestone 2 with the default below. Revision 4
rules that all of them stand, and Q28 led to R16.

### Q20. How the runtime learns the size of a transaction (milestone 2)

The runtime checks that the fee covers the encoded size. It is given the
transaction body, but the size also depends on the signature, which the runtime
never sees.

Default: the host passes the encoded size of the whole transaction next to the
body. The alternative, in which the runtime adds the signature length of the
scheme to the size of the body, would put the scheme table's lengths inside the
runtime.

### Q21. What the settings hold (milestone 2)

The runtime is given "the current settings" without a list of them.

Default: the fee rate and the treasury address. The runtime needs the treasury
address to decide whether a recipient is allowed, and it cannot derive it,
because it links no hash function.

### Q22. Which side checks the remaining transaction rules (milestone 2)

The specification assigns the nonce, the key and the signature to the host, and
the fee, the recipient and the balance to the runtime. It does not assign the
version, the chain ID or the rule that the amount is at least 1 wisp.

Default: the host checks the version and the chain ID, because they decide
whether the transaction belongs to this chain at all. The runtime checks the
amount, because it is part of what the action does.

### Q23. A key supplied when it should not be, or missing when needed (milestone 2)

The transaction's `public_key` is "present only when the sender has no stored
key".

Default: both directions are rules. A transaction that carries a key while one
is stored is invalid, and so is one that carries no key while none is stored.

### Q24. Runtime output that names an address twice (milestone 2)

Default: the host adds up the changes for each address before it checks them.
Splitting a debit across two entries therefore gains nothing.

### Q25. Whether a zero balance is stored (milestone 2)

An account "is created the first time the address receives coins". The
specification does not say what happens when a balance returns to zero. The
answer changes the state root.

Default: a balance of zero is never stored. An address with no entry has a
balance of zero, and an entry is removed when its balance reaches zero. The
same holds for lock ledger buckets. The state is then a function of who holds
what, and not of the history that led there. Authentication records are never
removed, because a nonce must never repeat.

### Q26. Where the host state lives, and what milestone 2 builds of the rewards (milestone 2)

Default: the host's state, its transaction rules and its checks on the
runtime's output live in `sc-chain`. The state is held in memory in ordered
maps. The state tree and its key namespaces arrive with block rules at
milestone 4, and storage at milestone 5.

Milestone 2 also builds the reward amounts, the fee split and the lock
schedule, because the supply property test needs them. Dividing the miner pool
by share weight stays in milestone 4. Until then the step that credits rewards
takes the payouts from its caller and refuses them unless they add up to the
miner pool exactly.

### Q27. How the fee pool is counted (milestone 2)

The host applies the runtime's changes only if they "sum to zero with the fee
pool counted". The specification does not say whether the runtime's output
names the fee pool.

Default: the output does not name it. The fee pool is not an account. The
changes must sum to exactly minus the `fee` field of the transaction, and the
host adds that fee to the block's total. A runtime can therefore neither keep a
fee nor charge more than the sender signed for.

### Q28. The four checks do not tie the credit to the recipient (milestone 2)

The four checks on the runtime's output stop a runtime from taking coins from
anyone but the sender, and from taking more than the amount plus the fee. They
did not require that the amount reaches the recipient named in the
transaction.

Ruled in R16: the host now also checks the exact effect of a transfer. The
test `the_four_rules_do_not_tie_the_credit_to_the_recipient` shows the fifth
rule refusing the output that the four let through.

### Q29. The host is given its runtime (milestone 2)

Default: the host's function that applies a transaction takes the runtime as
an argument, behind a one-method trait. The node passes `sc-runtime`, called
directly. The tests pass runtimes that misbehave, which is the only way to test
the checks on the output. In phase 2 the WASM runtime goes behind the same
trait.

### Q30. Limits of the integer types (milestone 2)

The specification does not say what happens when arithmetic would pass the
limit of its type. None of these can happen on a real chain, because the total
supply stays far below the 64-bit limit for tens of thousands of years.

Default: nothing wraps and nothing saturates silently.

- The runtime rejects a transfer whose amount would take the recipient's
  balance past the 64-bit limit.
- The host refuses runtime output whose sums or balances pass a limit.
- A transaction from a sender whose nonce is at the 64-bit limit is invalid.

### Q31. The workspace table still lists reward crediting under the runtime

The workspace layout says `sc-runtime` holds "accounts, transfers, fees, reward
crediting". The seams section says the host credits rewards and lock releases
to balances directly, and the runtime never computes emission.

Default: the seams section is followed. Reward crediting is in `sc-chain`. The
table reads as left over from revision 1.

### Q32. How the runtime is kept pure (milestone 2)

The runtime "does no I/O, reads no clock, uses no randomness and links no
cryptography" and must compile to WASM.

Default: `sc-runtime` is a `no_std` crate that depends only on `sc-primitives`.
`ci/check-runtime.sh` builds it for `wasm32-unknown-unknown` and fails if it
gains the standard library, a hash, a signature library, a source of
randomness or a host crate.

## Part 7. Rulings from revision 5 of the specification

Revision 5 of the specification, dated 2026-12-14, answers the milestone 3
report. Everything in this part is settled and is now written into the
specification itself.

### R18. The eleven defaults of milestone 3 stand

Q33 to Q43 stand as taken. They are kept in Part 8 as the record of what was
decided and why. The four that set what difficulty a chain computes are
restated in the specification:

- The digit step of the reference stays in (Q34). Exact agreement with the
  unchanged reference is worth more than removing a cosmetic step that moves a
  difficulty by at most half a percent.
- The Rust code follows the reference widened to 128 bits (Q35).
- A result of zero becomes 1, and no hash meets a difficulty of zero (Q36).
- Block 61 and share 121 are the first with a computed difficulty (Q37). The
  reference's limit of six target times bounds the effect of an old genesis
  timestamp.

### R19. One share chain

The share rules as first written let a miner keep a private share chain and
still produce valid blocks. Each of that miner's blocks would pay its whole
reward to that miner, and the chain would have no single share chain for
finality to count later. One block rule closes both gaps.

- Block rule 6: a block's share must have its parent block's share as an
  ancestor. The blocks of a chain therefore all lie on one share chain.
- The best share chain is the heaviest one that contains the share of the
  best main-chain block.
- A share that is not a block keeps the earlier rule: its candidate may name
  any known valid block.

In the code the rule is `share_descends_from_parent_block_share` in
`sc-chain`, and the fork choice is `ShareStore::heaviest_chain_through`. The
test `a_block_on_a_private_share_chain_is_rejected` builds the attack: the
block breaks no other rule, would pay its miner the whole pool, and is
rejected.

## Part 8. Questions settled by revision 5

Each of these was logged at milestone 3 with the default below. Revision 5
rules that all of them stand.

### Q33. Where LWMA-1 lives (milestone 3)

The workspace table puts difficulty in `sc-chain`. Both chains use the one
algorithm, and `sc-sharechain` cannot depend on `sc-chain`, because a block is
a share and block validation will call share validation.

Default: the algorithm and its two parameter sets live in `sc-pow`, below both
crates. `sc-chain` and `sc-sharechain` will each call it with their own window
of entries.

### Q34. The reference's digit step is part of the algorithm (milestone 3)

The published LWMA-1 function ends with a step its comment calls optional: it
rounds the result to three or four significant digits "for easy reading". The
step is inside the function body. R5 recorded a default to leave it out.

The specification says the generator "compiles the reference C++ unchanged" and
the Rust code "must match them exactly". Both cannot hold with the step left
out, so the earlier default is withdrawn.

Default: the step is in. The Rust function follows the reference to its last
line and equals it on every vector. The effect on the chain is that a
difficulty above 1,000 is a round number, at most half a percent from the
unrounded value.

The alternative is to edit the reference, by removing the step, and say so.
The Rust change would be the removal of one loop.

### Q35. The reference overflows 64 bits for the block parameters (milestone 3)

This is a fault in the reference, found by the generator. The reference
multiplies the average difficulty by N times (N + 1) times T times 99 in 64-bit
integers, and switches to a divide-first formula only above 2,000,000 times N
squared times T. For a window of 60 at 120 seconds that product passes 64 bits
when the average difficulty is above 424,250,337,476, while the switch comes
at 864,000,000,000. Between the two the reference as written returns a wrong,
wrapped value. For a window of 120 at 10 seconds the switch comes first, and
nothing wraps.

Default: as R5 already says, the Rust code uses 128-bit integers, where the
product cannot overflow, and keeps the reference's switch point. The generator
compiles the unchanged reference twice, as written and with its integers
widened to 128 bits by a macro. The two builds agree on every vector outside
that range. Inside it, 56 vectors are marked, and the Rust code must equal the
widened result.

That range means a block difficulty near 4e11, which is a hash rate of about
3.5 billion hashes a second. A test network will not reach it.

### Q36. A difficulty is never zero (milestone 3)

The reference can return zero: a window of difficulty 1 with slow blocks gives
1 times 99 divided by 600. Sixty-one of the committed vectors are zero. A
chain could get there if mining almost stopped for a few days. At zero the rule
"hash times D is less than 2 to the power 256" holds for every hash, and the
next average is zero again, so the chain could never recover.

Default: two guards. `next_difficulty` raises a result of zero to 1. At 1 every
hash is still a block, but the blocks then arrive at once and the difficulty
climbs tenfold per window, which a test shows. And `meets_difficulty` holds for
no hash when the difficulty is zero.

### Q37. When the window is full (milestone 3)

"Each [starting difficulty] applies until its window is full." The reference
needs N + 1 timestamps to measure N solve times.

Default: the window is full when the chain holds N + 1 entries, counting the
genesis entry. Blocks 1 to 60 carry 60,000 and block 61 is the first with a
computed difficulty. Shares 1 to 120 carry 5,000 and share 121 is the first.
The genesis timestamp is therefore in the first windows. It is a constant that
may lie well before the first mined block, and the algorithm's limit of six
target times on any one solve time bounds its effect.

### Q38. Inputs the reference does not handle (milestone 3)

The reference subtracts the target time from the oldest timestamp, which goes
below zero for a timestamp in the first seconds of 1970. It also assumes its
sums fit.

Default: both are errors, and the share or block is invalid. A window whose
oldest timestamp is less than the target time is refused. A window whose
difficulties sum past 128 bits is refused. The tests show that the sum is the
only step that can overflow.

### Q39. How RandomX is run (milestone 3)

The specification fixes the algorithm and the mode: light to verify, fast to
mine. It leaves the library's speed options open. None of them changes a hash.

Default:

- The just-in-time compiler is used where the CPU supports it, with the
  library's `SECURE` option, which keeps its pages from being writable and
  executable at once. Measured through the binding: 12.3 ms per hash in light
  mode, the same as without the option at milestone 0.
- Hardware AES and the faster Argon2 routines are used when the CPU has them.
- Large pages are not used. They need system configuration.
- The verifier keeps the machines of the two most recent keys, 256 MB each, so
  the change from one key to the next does not rebuild a cache per share.
- RandomX is always built optimized, whatever the Rust profile, and with
  `ARCH=default`, so a binary is not tied to the CPU it was built on.

### Q40. RandomX's own tests under a changed salt (milestone 3)

`ci/check-randomx.sh` builds RandomX twice. Unchanged, its test program passes
all 95 tests. With the Scarecrow salt, 75 pass, 18 are skipped as tied to the
upstream salt, and the program then stops at test 94, which lacks that guard.
See the correction under V2.

Default: the script requires exactly that outcome and fails on any other. The
property test 94 is about, that the floating point rounding mode is restored
after a hash, is checked by the vector generator instead.

### Q41. A build variable that makes a wrong build on purpose (milestone 3)

"The startup self-test fails on a build with the wrong salt" needs a build with
the wrong salt.

Default: the build script of `sc-pow` reads one variable,
`SC_POW_WRONG_SALT_FOR_SELF_TEST`. Set to 1, it builds RandomX with a fixed
wrong salt and prints a warning. It can set no other salt. `ci/check-randomx.sh`
uses it to build the self-test in a separate directory and requires it to fail
with the self-test's own message. A node built this way does not start.

### Q42. The self-test (milestone 3)

Default: the self-test hashes one fixed input under one fixed key in light
mode, with the engine the node will use, and compares 32 bytes. It takes about
half a second. Its expected hash is the first committed vector, written by the
C++ generator. Calling it at startup is milestone 7, when the node is built.

### Q43. Cloning needs the submodule (milestone 3)

RandomX is a git submodule, as V3 decided, so its source is not in this
repository and a clone needs `git submodule update --init`, which fetches from
GitHub. The build fails with that instruction if the source is missing. The
alternative is to copy the source into the repository.

## Part 9. Rulings from revision 6 of the specification

Revision 6 of the specification, dated 2026-12-14, answers the milestone 4
report. Everything in this part is settled and is now written into the
specification itself.

### R20. An uncle must be the child of an ancestor

Q47 read share rule 4 as written, which let a share from any old fork be an
uncle. Checking such a share needs the whole fork behind it, so a node that
syncs later, or one that has pruned, could not verify the block. The rule is
tightened so that an uncle depends only on the best share chain.

- An uncle of a share at height n has height n-1, n-2 or n-3, and its parent
  is an ancestor of that share.
- One share may not list an uncle twice, and an uncle's own uncles are not
  counted. Both stand from the default of Q47.
- After a block race, the losing block's own share can still return as an
  uncle. Shares built on top of it cannot. This raises the cost recorded under
  Q53 slightly, and it is accepted.

This is a consensus change. In the code it is the rule
`uncle_parents_are_ancestors` in `sc-sharechain`, run after
`uncles_are_not_ancestors`, with the error `UncleParentNotAnAncestor`. The
miner's choice of uncles, `choose_uncles`, takes only shares that pass it. The
tests:

- `an_uncle_whose_parent_is_not_an_ancestor_is_rejected` replaces the test
  `an_uncle_need_not_be_a_child_of_an_ancestor`, which stated the old reading.
- `an_uncle_on_a_fork_that_split_long_ago_is_rejected` and
  `an_uncle_whose_parent_is_any_ancestor_in_range_is_accepted` cover the two
  sides of the rule.
- `a_share_whose_parent_is_not_an_ancestor_is_not_chosen` covers the miner.
- `after_a_block_race_the_losing_share_returns_as_an_uncle_and_its_children_do_not`
  in `sc-chain` builds the race the ruling describes.

### R21. The other fourteen defaults of milestone 4 stand

Q44 to Q46 and Q48 to Q58 stand as taken. They are kept in Part 10 as the
record of what was decided and why. Revision 6 writes several of them into the
specification:

- The state root of Q44 is now part of the data model.
- The `tx_root` tree of Q45 is allowed: a standard construction built only
  from library calls, and checked against independent vectors, is not
  hand-written cryptography. The rules for the coding agent now say so.
- The genesis constants of Q46 stand for development. The public test network
  gets a new genesis at milestone 7, whose timestamp is the announced start and
  whose note includes the ID of a recent Bitcoin block.
- Q51 stands with no consensus rule. At milestone 7 the node refuses to mine
  to an address it cannot sign for.
- Q54 stands until storage replaces it.

### R22. Direction for storage

Milestone 5 follows these:

- The stored state tree keeps one version per block, and the state of each of
  the last 720 blocks stays reachable.
- A reorganization deeper than 720 blocks replays stored blocks from genesis,
  without repeating proof-of-work checks.
- After every block, the stored tree's root must equal the root of a tree
  built from nothing.
- Shares on the best share chain, and their uncles, are kept for good. Every
  other share is pruned after 7 days.

## Part 10. Questions settled by revision 6

Each of these was logged at milestone 4 with the default below. Revision 6
rules that all of them stand except Q47, which R20 changes.

### Q44. What the state root is (milestone 4)

The specification names one Jellyfish Merkle Tree with three namespaces. It
does not give the keys, the values or the version of the tree a root is read
from.

Default:

- The tree holds one entry for each balance, each authentication record and
  each lock ledger bucket. A zero entry is never stored (Q25), so it is never
  in the tree.
- Key bytes are one namespace byte and then the fields as Borsh: `0x01` and
  the address for a balance, `0x02` and the address for an authentication
  record, `0x03`, the day and the address for a lock ledger bucket. The day
  comes first so that the buckets of one day are neighbours for storage.
- The tree is addressed by the SHA3-256 hash of the key bytes. Values are the
  Borsh bytes of the balance, the record or the wisps.
- The state root is the root of the tree that holds exactly those entries. It
  does not depend on the order or the history of writes. The code builds the
  tree from nothing for each root, which is the definition. Storage may keep
  a tree up to date instead and must arrive at the same root.
- The root of the empty state is the tree's placeholder, the 32 bytes of the
  text `SPARSE_MERKLE_PLACEHOLDER_HASH__`.

Checked two ways. `tests/vectors/state_tree_vectors.py` states the tree in
full without the `jmt` crate, as a binary sparse Merkle tree in which a
subtree with one entry is replaced by that entry's leaf, and the Rust code
matches its 14 vectors. A property test writes the same entries to a stored
tree in several versions and random order, and gets the same root.

`jmt` reports storage errors as `anyhow::Error`, so `anyhow` is a direct
dependency of `sc-chain`. It is used to name that one type and nowhere else.

### Q45. `tx_root` is a small tree written here (milestone 4)

R15 fixed `tx_root` as the RFC 6962 tree with SHA3-256. No maintained crate
offers that tree over an arbitrary hash without bringing a second hash
implementation, and the rule against hand-written cryptography names hashing,
signatures, key derivation, encryption and RandomX.

Default: `sc-crypto::merkle` arranges calls to the library's SHA3-256 in the
RFC 6962 shape, in about 30 lines. Every hash is the library's. An independent
Python script gives the roots for 0 to 9, 15, 16, 17 and 100 entries, and the
Rust code matches them. If this counts as hand-written cryptography, the
alternative is to depend on a crate for it.

### Q46. The genesis constants (milestone 4)

> Ruling: the timestamp and note change with each release candidate, on its own branch, and `main` carries the newest one's (Q95). The ID below no longer exists in the code. The rest stands.

The specification says the genesis timestamp and note are constants and does
not give them. It gives the genesis share no proof of work and no weight.

Default:

- Timestamp 1,797,206,400, which is 2026-12-14 00:00:00 UTC.
- Note: the 32 bytes of `Scarecrow test network, phase 1.`
- `share_difficulty` and `block_difficulty` are both 0. A difficulty of zero
  is what "no proof of work" means in the header, and it makes the other
  sentences true without a special case: the genesis share adds no weight to
  a payout window and no cumulative difficulty to either chain.
- `prev_share` is 32 zero bytes, the uncle list is empty and the nonce is 0.
- The genesis state is empty, so its `state_root` is the placeholder of Q44.

The genesis ID is
`a7c35942839d09ab1236adbaf1ae82015dbf9280c405b56fc229a1d72c7ce79d`. An
independent script builds the header byte by byte and gets the same ID. A
reset of the test network needs a new timestamp or note.

The difficulty windows include the genesis entry until they are full, and the
starting difficulty applies until then (Q37), so its zero difficulty is never
read by LWMA-1.

### Q47. What an uncle may be (milestone 4)

Share rule 4 says an uncle is a valid share that is not already an ancestor or
an uncle in this chain, with a height one to three below the share's.

Default: the rule is read as written, and nothing is added.

- An uncle need not be a child of an ancestor. Any valid share at an allowed
  height counts, even one from a share chain that split long ago. Every uncle
  cost its full difficulty in work, so this gives no free weight.
- One share may not list the same uncle twice.
- "Already an uncle in this chain" looks at the uncles of the share's
  ancestors. Only the ancestors one to three heights above the uncle can
  hold it.
- An uncle's own uncles are not counted, in weight or in cumulative
  difficulty.

A stricter reading would require an uncle's parent to be an ancestor. That is
a consensus change, so it is not taken without a ruling.

Ruled in R20: the stricter reading is taken. An uncle's parent must be an
ancestor of the share that lists it. The other three points stand.

### Q48. The timestamp rule on a young chain, and a timestamp ahead of the clock (milestone 4)

Rule 3 uses the median of the last 11 shares. Shares 1 to 10 have fewer.

Default: the median of the shares there are, back to the genesis share. With
an even count the later of the two middle values is taken, so the rule is the
same code at every height: sort, and take the entry at half the length.

The second half of rule 3 depends on the node's clock. A share that is more
than 60 seconds ahead is refused now and may be accepted later. It is the only
rule whose answer can change, so the node treats that refusal as "not yet"
and never records such a share as invalid. Everything else about a share is
the same on every node.

### Q49. Rounding in the payout (milestone 4)

Rule 7 gives an uncle's miner 80% and the includer 20%. Most difficulties do
not divide by five.

Default: the uncle's miner receives 80% rounded down, and the includer
receives the rest, so the two parts always add up to the uncle's full
difficulty. For a difficulty of 4,999 that is 3,999 and 1,000.

Rule 8 says the division is computed in 128-bit integers. The product of the
pool and a weight passes 128 bits only when a miner's weight in one window is
above 2 to the power 64, far beyond any real chain.

Default: such a block is invalid. Nothing wraps and nothing saturates.

### Q50. A block that fails a block rule can still be a share (milestone 4)

Block rule 1 says the header of a block is a valid share. The share rules do
not look inside the candidate beyond rule 5.

Default: when a block fails a block rule, its share is kept if it passes the
share rules. That covers a block with a wrong state root, a wrong `tx_root`,
an invalid transaction or a share off its parent block's share chain. The
work was done and the share rules say it counts. A node then treats it as any
other share: it has weight in the payout window if it is on the best share
chain. A block over the size limit is refused whole, before anything is
hashed.

The other reading, that a failed block is dropped entirely, would make share
validity depend on the transactions, which the share rules avoid on purpose.

Narrowed by Q149: the share of a block refused for its body is kept and keeps
its weight, but nothing can be built on it. It is a dead end.

### Q51. The miner address is not checked (milestone 4)

No share rule looks at the `miner` field. A share may name an address with an
unknown scheme, or the treasury.

Default: no rule. A payout to an address nobody can sign for is locked and
then unspendable, at the cost of the miner who named it. The treasury address
cannot sign either, and a miner who names it gives coins to the treasury.

### Q52. Ties in fork choice (milestone 4)

The specification orders chains by cumulative difficulty and does not say
what happens between equals.

Default: the block a node received first stays the best block, and between
share chains of equal weight the share received first wins. This is local to
a node and is not a consensus rule. Two nodes can disagree until the next
block or share breaks the tie.

### Q53. A fork of the main chain is a fork of the share chain (milestone 4)

This is an observation about R19, not a change to it. Rule 6 ties each block
to its parent block's share, so two blocks at the same height start two share
chains. When one side wins, the shares mined on the other side after the fork
are off the best share chain. Those within three heights can come back as
uncles at 80%. The rest earn nothing.

In the earlier design a share chain could span a main-chain fork, and those
shares would have kept their weight. The cost of R19 is therefore that share
miners on the losing side of a block race lose up to the length of the race,
at about twelve shares for each block. Nothing is changed for this.

### Q54. What a node keeps in memory at milestone 4 (milestone 4)

Storage is milestone 5. Replaced at milestone 5 by Q62.

Default: a node keeps every share and every block it has accepted in memory,
and with each block the whole state after it. A reorganization then needs no
replay: the best block's state is at hand. Nothing is pruned, so the seven-day
share retention of R4 is not built yet. Milestone 5 replaces all of this, and
the state after each block will have to be reachable some other way.

Each block also keeps the RandomX key for its children. A child inherits its
parent's key unless the key height changes, so finding the key does not walk
the chain. A test compares the kept key with a plain walk for every block of
a chain that crosses two key changes.

### Q55. How consensus is tested without millions of hashes (milestone 4)

The starting difficulties are constants: 5,000 for a share and 60,000 for a
block. Two hundred blocks cost about twelve million RandomX hashes.

Default: the share and block rules take the proof of work as an argument, the
trait `ProofOfWork`. A node passes the real verifier. Consensus tests pass a
stand-in whose hash depends only on the nonce, so a test decides how good
each hash is. The stand-in is one file outside every crate, included by path
from test code only. `ci/check-fake-pow.sh` fails if a library or a binary
could reach it, or if anything but the real verifier implements the trait
outside test code.

Real RandomX is covered separately: the tests of milestone 3, and the miner
tests of Q57.

Tests need chains of thousands of blocks, so test builds are optimized
(`opt-level = 2` for the `dev` profile). Overflow checks are switched on for
release builds as well, as a second line of defence behind the checked
arithmetic of the consensus code.

### Q56. What "one node mines 200 blocks and every reward vector matches" means (milestone 4)

The reward vectors of the specification are at heights 0, 1, 10,800, 21,600
and 21,601, and for fees and maturity. A run of 200 blocks reaches only the
first two, and no transaction can exist before height 5,760, because every
coin until then is a locked reward.

Default: the sentence is tested in three parts.

- `one_node_mines_200_blocks_and_every_reward_matches` mines 200 blocks and
  about 2,400 shares with three miners, and after every block compares every
  balance and every bucket with a second statement of the reward rules that
  the test keeps itself. That model does not read the chain.
- `rewards_mature_after_eight_days_and_can_be_spent_in_that_block` runs the
  same comparison for 5,765 blocks. Block 5,760 releases day 0, and a transfer
  in that block spends from it and pays a fee.
- The vectors at heights 10,800 and above stay as tests of the reward
  functions, from milestone 2.

Both runs use the stand-in of Q55 and a simulated clock that advances with the
work done, at 500 hashes a second, so difficulties stay near their starting
values.

### Q57. The miner, and what `scarecrowd` does at this milestone (milestone 4)

The workspace table puts the miner in `sc-node`. A node program needs
storage and a network to be of use.

Default: `sc-node` gains a library with the miner. `Miner::search` hashes in
fast mode on several threads and returns the lowest nonce that meets the share
difficulty, whatever the number of threads, so a run can be repeated.
`mine_step` builds a template on the best chain, searches, and hands a block
or a share to the chain, which checks it in light mode like anything it
receives. The `scarecrowd` program itself still only prints its version. It
is filled in when storage and networking exist.

The miner is tested with real RandomX: the same nonce on one thread and on
many, agreement with light mode, one block mined in CI, and a 200-block run
by hand. In those tests the node's clock is simulated from the hash count, so
they give the same blocks on any machine. No consensus code reads a clock.

### Q58. Small defaults (milestone 4)

- A share's version must be 1 and its chain ID must be the network's. The
  specification gives the fields and no rule for them.
- The cheap share rules run first, and the proof-of-work hash is computed
  last and once. A block whose share is already known is not hashed again.
- A share whose `prev_block` has no computable next difficulty is treated as
  naming an unknown block. LWMA-1 fails only on timestamps before 1970 or
  sums past 128 bits, so this cannot happen on a real chain.
- A cumulative difficulty that would pass 128 bits makes a share or a block
  invalid.
- Uncles are chosen by the miner, not by consensus. The built-in miner takes
  up to three, lowest height first and then in order of arrival.
- A template's timestamp is the miner's clock, or one second after the median
  if the clock is not later than it.

## Part 11. Rulings from revision 7 of the specification

Revision 7 of the specification, dated 2026-12-14, answers the milestone 5
report. Everything in this part is settled and is now written into the
specification itself.

### R23. The nine defaults of milestone 5 stand

Q59 to Q67 stand as taken, and no code changes. They are kept in Part 12.
Three limits that the milestone 5 report named are accepted for phase 1, each
with its answer in phase 2:

- Kept shares grow by about 8,640 a day, in memory and on disk. On the main
  network a new node starts from a finalized checkpoint, and only archive
  nodes keep the shares behind it.
- A reorganization deeper than 720 blocks replays the chain. On the main
  network, finality stops reorganizations at the last checkpoint.
- Each block computes its state root twice. This costs little at phase 1
  sizes.

A note for phase 2 (to-agent/0059): until a checkpoint exists, a new node
checks every share from the genesis, about 12 ms each, and catching up grows
with the chain's age. Whether a new node must check every old share at all
is a question of trust, and belongs to phase 2. Nothing about it changes in
phase 1; Q142 only gives the checks more cores.

### R24. Checking proof of work is not cheap

The networking section used to say that a flood of bad shares costs the
sender more than the receiver. That is false for RandomX: checking one share
takes about 12 ms, and a share with a made-up hash costs nothing to send.
Networking follows these rules:

- Every cheap check runs before the hash: version, chain ID, known parent,
  height, difficulty field and timestamp.
- A peer that sends a share or block whose proof of work fails is
  disconnected at once and banned for 24 hours. An honest peer never sends
  one, because it checks before forwarding.
- Unsolicited shares are taken only within 64 heights of the node's best
  share. Older shares are taken only as answers to the node's own sync
  requests.
- Each peer has a budget of 30 proof-of-work checks a minute for unsolicited
  shares, five times the normal rate. Shares past the budget are dropped
  unchecked, and the peer is not penalized for them.

### R25. Direction for networking

Milestone 6 follows these:

- The repository carries no real seed addresses. Tests use local addresses
  only, and the public seed list is added at milestone 7. This is now also a
  rule for the coding agent.
- The node identifies itself to peers as `scarecrowd/` plus its version and
  nothing else.
- The node never sets its clock from peers. It logs a warning when most
  shares from peers arrive more than 30 seconds ahead of its own clock.
- The transaction pool is capped at 16 MB. Each transaction is checked
  against the current state before it enters, and the lowest fee per byte is
  evicted first.
- A node keeps at most 8 outbound and 64 inbound connections.

## Part 12. Questions settled by revision 7

Each of these was logged at milestone 5 with the default below. Revision 7
rules that all of them stand.

### Q59. The database (milestone 5, 2026-12-14)

The specification prefers redb and accepts RocksDB.

Default: redb 5.0.1, one file `chain.redb` in the data directory. It is
written in Rust, depends only on `libc`, and needs no C++ build. Every write
uses two-phase commit and waits until the data is on disk, so a crash
during a commit leaves the previous commit in force. Old data need not wait
(Q136). Tests that do not
restart use redb's in-memory backend through `Chain::new`.

### Q60. What "one version per block" means (milestone 5, 2026-12-14)

R22 asks for a stored state tree with one version per block, with the state
of each of the last 720 blocks reachable. A block on a side chain has no
height of its own in a tree whose versions are numbered.

Default: the stored tree's versions are the heights of the best chain:
version h is the state after the best chain's block at height h. Every
block, best or not, is stored with its change to the state: each entry it
touches, with the value before and after. When a new best block extends the
old one, the tree gains one version. When it is on another branch, the tree
is rewound to the last block both chains share and the new branch's changes
are written as its versions. The state of any block whose branch leaves the
best chain at one of the last 720 heights is found from the best state and
the stored changes. Versions and changes below that are pruned, and the tree
stays the same size however long the chain grows.

A reorganization whose fork is below the oldest stored version replays the
stored blocks from genesis with the block rules but no proof-of-work check,
as R22 asks, rebuilds the tree, and checks every rebuilt root against the
block's state root. The same replay finds the state of a block on such a
branch. A test runs a reorganization 730 blocks deep.

### Q61. Which root a block is checked against (milestone 5, 2026-12-14)

Default: the consensus code does not change. A block is still checked
against the root of a tree built from nothing, as at milestone 4. When the
block is stored, the stored tree's root for its version must equal its state
root as well. If it does not, nothing is written and the chain reports a
storage error, not an invalid block. A property test checks, after every
block of random runs with forks and reorganizations, that the stored root at
the best height equals the root built from nothing, that every stored
version has the state root of the best chain's block at its height, and that
every known block's state is reachable. Both trees are computed for each
block. At phase 1 sizes that costs little.

### Q62. What is kept in memory and what is read at start (milestone 5, 2026-12-14)

This replaces Q54.

Default: a node keeps in memory every block, every share that is not
pruned, and the state after the best block. It no longer keeps the state
after every block. It also keeps the state after the last block it accepted
that did not become best, so following a competing chain block by block
needs no replay. At start it reads every block and share from disk. It does
not check them again: they were checked when they arrived, and the node
trusts its own data. It does check that the stored state of the best block,
read back from the tree, has the block's state root, both from the stored
tree and from a tree built from nothing. A database that fails these checks
is refused. There is no repair. The test network can be reset.

### Q63. Share pruning (milestone 5, 2026-12-14)

R22: shares on the best share chain, and their uncles, are kept for good.
Every other share is pruned after 7 days.

Default:

- "After 7 days" is measured against the best block's timestamp, not the
  node's clock, so no clock is read. A share whose timestamp is more than
  7 days before it is pruned unless it is on the best share chain or an
  uncle of a share on it.
- Pruning runs, and is written, with each new best block.
- A share is removed only after all of its children are, so no stored share
  is left without its parent.
- Since Q150, a share is also kept while a share that stays lists it as an
  uncle.
- A side block whose share is pruned stays stored. Blocks are never pruned.
- A consequence: a fork of the share chain older than 7 days cannot be
  followed, because its shares are gone.

### Q64. What one write holds (milestone 5, 2026-12-14)

The specification: every write that follows from one block is committed
atomically.

Default: a share is one write. A block's share is written first, as a
share, because it is valid as a share even if the block is not (Q50). The
block is then one write: the block itself, its change to the state, the new
tree versions, the best block, pruned tree versions and changes, and pruned
shares. A crash between the two leaves a stored share without its block,
which is the same as a share whose block failed. The block can be received
again. Each block and share is stored with its arrival number, so ties in
fork choice break the same way after a restart.

### Q65. Storage errors (milestone 5, 2026-12-14)

Default: `Chain::add_share` and `add_block` return a `ChainError` that is a
share error, a block error or a storage error. A storage error says nothing
about the share or the block. The chain that returned one must not be used
again: the node stops, and restarts from its last commit. The in-memory
structures are changed only after a commit succeeds.

### Q66. How "a node killed during a write restarts cleanly" is tested (milestone 5, 2026-12-14)

Default: a test starts its own test program again as a child process that
mines into a data directory as fast as it can, with a block race every few
blocks. The test kills it 20 times, at fixed pseudo-random moments between
150 and 600 milliseconds after start, so almost every kill lands in a
write. After each kill the directory must open, the stored tree must match
the best block, every share's parent must be stored, and the best chain's
cumulative difficulty must not have gone down. After all 20, the chain must
have grown. A version of the code that writes the best block apart from the
tree fails this test.

A kill does not lose what the operating system holds in its write cache. A
power cut could. Since 2026-12-17 that is tested too, on a disk made for it
(Q136).

### Q67. The peer list, checkpoints and `scarecrowd` (milestone 5, 2026-12-14)

Default: the peer list is stored at milestone 6, when there are peers. The
checkpoint table exists, keyed by block ID, and nothing writes it, as the
seam asks. `scarecrowd` still prints its version. `Chain::open(data_dir)` is
what its `--data-dir` option will call when networking gives the program
something to run.

## Part 13. Rulings from revision 9 of the specification

Revision 9 of the specification, dated 2026-12-14, answers the milestone 6
report and adds what milestone 7 must build for two apps that follow it.
Everything in this part is settled and is now written into the
specification itself.

### R26. A share names only a block on its own share chain (Q68)

Q68 is fixed with a tighter share rule, not with more storage. Its cause was
the milestone 0 default that let a share's candidate name any known valid
block.

- Share rule 5 now reads: a share's candidate must name as `prev_block` a
  known valid block whose share is an ancestor of this share, with the next
  height and the correct block difficulty. That block need not be the most
  recent one among the ancestors.
- Any block a best-chain share can name then lies on the best share chain,
  which is never pruned, so a new node can always check it. Pruning stays as
  milestone 5 built it.
- Block rule 6 is implied by the new rule, and stays as a safeguard.
- Shares that could never become valid blocks, such as shares on a private
  share chain that name the public block, are now rejected as shares. The
  private-share-chain test shows this.
- One share must not force a walk of the whole share chain before its proof
  of work is known: the check runs after the proof-of-work check, or costs a
  few lookups.

Replaced by Q149: the candidate names the newest block on the share's chain,
not any block on it.

### R27. Four defaults of milestone 6 change

- **Q70.** A ban also covers the peer's IP address, or its /64 prefix for
  IPv6, because a node takes a new peer ID at every start. Loopback
  addresses are never banned by address, so local tests still work. Node
  identity stays a new key at every start.
- **Q75.** When a reorganization undoes a block, its transactions go back
  into the pool if they are still valid.
- **Q81.** `scarecrowd` gains `--listen <ip:port>`, repeatable. The default
  stays port 28280 on every interface.
- **Q84.** Proof of work is checked on a small pool of worker threads, never
  on the networking event loop.

Three network tests are added: a banned peer cannot return from the same
address under a new peer ID; a node stays connected to its peers while it
checks a long run of shares during sync; and a transaction in a block undone
by a reorganization returns to the pool and is mined again.

### R28. The fifteen other defaults stand

Q69, Q71 to Q74, Q76 to Q80, Q82, Q83 and Q85 to Q87 stand as taken. Peer
exchange stays unchecked for phase 1. The main network will need protection
against a node being surrounded by one operator's peers.

### R29. Measure before other milestone 7 work

Milestone 7 ends with the public test network, which needs seed servers.
Before other milestone 7 work, one node's peak memory and CPU are measured
with real RandomX, while it follows local miners for an hour and while a new
node syncs from genesis. The figures go in a short note, from which the seed
servers are sized.

### R30. Additions for milestone 7

Two apps follow milestone 7 in a second repository: a graphical wallet that
runs its own node and miner, and a block explorer called the Barn. Milestone
7 builds what they need from this repository.

- **Recovery phrase.** A wallet starts from 32 bytes of random entropy, shown
  once as a 24-word phrase in the BIP39 English encoding. Only BIP39's word
  encoding and checksum are used, not its seed derivation. The key for
  address number *i* comes from ML-DSA-44 key generation with a 32-byte seed:
  HKDF-SHA3-256 with the entropy as input key material,
  `scarecrow/wallet/v1` as salt, and *i* as a 4-byte little-endian integer as
  info. The key file stays encrypted under a passphrase, and the phrase is
  never written to disk. The CLI wallet and the graphical wallet use the same
  derivation. Q135 changed the level and the salt.
- **RPC for the apps.** Read methods cover blocks with their transactions,
  shares, the payout window, accounts with their lock buckets, the pool and a
  transaction's status. A WebSocket subscription reports new blocks, new
  shares and changes of best chain. The node keeps no address index.
  `--rpc-public` serves read methods on a second address; submitting
  transactions and every mining method stay on the local address only.
- **Portability.** The node will be bundled into Windows and macOS apps.
  Linux-only code is avoided wherever a portable option exists, and any place
  where none does is logged here.

## Part 14. Questions settled by revision 9

Each of these was logged at milestone 6 with the default below. Revision 9
rules on all of them: Q68 by R26, Q70, Q75, Q81 and Q84 change by R27, and
the other fifteen stand by R28. The text of each is kept as it was logged.

### Q68. Pruning can leave a side block that a new node cannot check (milestone 6, 2026-12-14). A finding that may change the specification

> Ruling: fixed by R26 with a tighter share rule; pruning is unchanged.

The retention rule keeps the best share chain and its uncles, and prunes
other shares after 7 days. A stored block on a side chain keeps its own
share, but not necessarily the shares its share builds on: the parent and
uncles of a side block's share can be pruned. A node that syncs from
genesis receives the block but cannot check its share, so it cannot store
the block. If a later best-chain share's candidate names such a side block
as `prev_block`, the new node cannot follow the best chain, and sync stops.
A miner can bring this about at will by mining on an old side block.

Default: no change. The pruning code is as milestone 5 left it, and the
test that syncs past the pruning limit uses an orphan share that no block
builds on. One fix would keep the share ancestry of every stored block,
back to where it joins the best share chain. That changes the retention
rule, so it waits for a ruling.

### Q69. The handshake carries two fields beyond those the specification names (milestone 6, 2026-12-14)

The specification names chain ID, protocol version, best block height and
best share height. Default: the handshake also carries `agent`, which is
`scarecrowd/` and the version as revision 7 directs, and `listen_port`, so a
node can share the address of a peer that dialed it: the port a connection
comes from is not the one the peer listens on. A peer on another chain ID or
protocol version is disconnected. (Q159 added a third: `best_block_work`.)

### Q70. Bans are by peer ID only (milestone 6, 2026-12-14)

> Ruling: changed by R27. A ban also covers the IP address, or the /64 prefix for IPv6; loopback is never banned by address.

Default: a ban names a libp2p peer ID, and lasts 24 hours, as R24 says. The
node does not ban IP addresses: that would ban every node behind one
address, and on a test network many share one. A banned node can come back
under a new peer ID. Then it costs one proof-of-work check per new ID, since
the first failure bans it. Bans are stored, so a restart keeps them.

### Q71. A node takes a new peer ID each time it starts (milestone 6, 2026-12-14)

Default: the libp2p identity is generated at start and not stored. Nothing
in phase 1 needs a stable one, and a stored key would be one more file to
protect. The stored peer list holds addresses, not peer IDs.

### Q72. The handshake is repeated as a status message (milestone 6, 2026-12-14)

Default: a node sends its handshake again every 5 housekeeping ticks (5 s
at the default tick of 1 s), so peers learn its new heights. A peer that has
sent no handshake within 30 ticks of connecting is disconnected. A peer
that does not speak the chain's sync protocol is disconnected at once.

### Q73. Where the proof-of-work rules of R24 apply (milestone 6, 2026-12-14)

R24 names shares. Default: the 64-height window and the budget of 30 checks
a minute apply to unsolicited blocks as well as shares, since a block
carries a share and costs the same hash to check. A ban follows a failed
proof of work in either. Everything a node asked for (headers, blocks and
shares in answer to its own sync requests) skips the window and the budget.
The window is measured on share height, in both directions from the best
share.

### Q74. Headers are checked before bodies, and blocks are checked again (milestone 6, 2026-12-14)

Sync step 2 checks proof of work and difficulty on headers before bodies are
fetched. Default: a header is the block's share header and its candidate.
The check covers linkage, the candidate commitment, the block difficulty
from LWMA-1 over the headers so far, and the proof of work against the
block difficulty. The block is then added by the ordinary block rules, which
compute the hash again. Sync therefore hashes each block twice. This is the
simplest course that keeps the block rules as the only way in.

### Q75. The transaction pool (milestone 6, 2026-12-14)

> Ruling: changed by R27. Transactions of a block undone by a reorganization go back into the pool if still valid. The rest stands.

R25 sets the cap (16 MB), the check against current state and eviction by
lowest fee per byte. Default:

- A sender may queue several transactions with consecutive nonces. Each is
  checked against the current state with the sender's earlier pooled
  transactions applied first.
- A transaction cannot replace one with the same nonce.
- Evicting a transaction also evicts that sender's later ones, which could
  not be included without it. A new transaction that would be the one
  evicted is refused with `Full`.
- After each new best block the pool is checked again against the new
  state, and what no longer fits is dropped. Transactions from blocks that
  a reorganization removes are not put back. Their senders send them again.
- Block selection takes the highest fee per byte among the next transaction
  of each sender, until the size limit. Fees per byte are compared by
  cross-multiplying in `u128`, so no division rounds.

### Q76. Gossip settings (milestone 6, 2026-12-14)

Default: gossipsub runs in anonymous mode. Messages are not signed by peer
keys, since shares, blocks and transactions carry their own proofs. The
message ID is the SHA3-256 hash of the content, so a share that arrives
twice is dropped as a duplicate. Gossip messages over the limit of the
maximum block size plus 64 KiB are refused by gossipsub. A node forwards a
message only after it passes the rules. A share or block that waited for a
missing parent is published when it is finally added, if it came by gossip.
What came in answer to sync requests is not published.

### Q77. The clock warning (milestone 6, 2026-12-14)

R25 says to warn when most shares from peers arrive more than 30 s ahead of
the node's clock. Default: the node keeps the last 20 share timestamps
received by gossip. It logs a warning when more than half are over 30 s
ahead, at most once every 600 s. The node never sets its clock from peers.

### Q78. Offences that are not a failed proof of work (milestone 6, 2026-12-14)

The specification says a peer is disconnected after repeated offences.
Default: each invalid share, block, transaction or message that is not a
failed proof of work is one offence. Five offences on one connection
disconnect the peer, with no ban: it may reconnect with a clean count. A
transaction counts only if it fails whatever the state: an unknown version,
another chain ID, a key that does not match the sender, or a bad signature.
A wrong nonce, or a key supplied or missing against the stored one, can come
from an honest peer on another best block, and is ignored.
A share past the budget or outside the window is not one either, as R24
says.

### Q79. Peer exchange and the address book (milestone 6, 2026-12-14)

Default: every 10 ticks, while there is room for more outbound peers, a node
asks a peer for up to 32 addresses. Learned addresses are not checked before
they are stored. The book holds at most 1,000 addresses. A failed dial waits
10 ticks per failure in a row before the next try. An address that fails 10
times is dropped, but a seed address is never dropped. The book and the bans
are written to the database every 10 ticks when they change, and when the
node stops.

### Q80. Two nodes that dial each other at once (milestone 6, 2026-12-14)

libp2p allows a second connection to the same peer. Default: up to two
connections per peer are allowed, so that both of a crossed pair are made.
Then both nodes keep the connection dialed by the node with the smaller peer
ID, and close the other. (Since Q181 it is closed 5 seconds later.) A request that fails because its connection was the
one closed does not count against the peer.

### Q81. No option for the peer-to-peer listen address (milestone 6, 2026-12-14)

> Ruling: changed by R27. `--listen <ip:port>`, repeatable, is added.

The specification gives `scarecrowd` the options `--network`, `--data-dir`
and `--seed`. Default: the node listens on port 28280 of every interface,
and there is no option to change it. Tests set the address in the node's
config. Two nodes on one machine cannot both run from the command line. If a
listen option is wanted, it is one line to add.

### Q82. The default data directory (milestone 6, 2026-12-14)

Default: `.scarecrow/testnet` in the home directory, found from `HOME` when
the node starts. The path is never logged, so logs carry no username.

### Q83. Stopping the node (milestone 6, 2026-12-14)

Default: `scarecrowd` handles no signals. Every database write is atomic
(milestone 5), so an interrupted node restarts cleanly. At worst it loses up
to 10 ticks of changes to the peer list.

### Q84. Where proof of work is checked (milestone 6, 2026-12-14)

> Ruling: changed by R27. Proof of work is checked on a small pool of worker threads.

Default: proof-of-work checks run on the node's event loop, one at a time.
The budget bounds what peers can make it spend. A thread pool for checks can
come later if measurements call for it.

### Q85. The storage format is 2 (milestone 6, 2026-12-14)

Milestone 6 adds the `peers` and `bans` tables. Default: the storage format
becomes 2, so a milestone 5 database is refused rather than migrated, as the
rule against migrations says. Delete the data directory to start again.

### Q86. The miner and RPC stay at milestone 7 (milestone 6, 2026-12-14)

Default: `scarecrowd` at milestone 6 syncs, relays and keeps a pool, but
mines nothing and serves no RPC. `--mine`, `--address`, `--threads` and
`--rpc-bind` are refused as unknown options.

### Q87. The Zlib licence is allowed (milestone 6, 2026-12-14)

`libp2p-gossipsub` brings `foldhash`, through `hashlink` and `hashbrown`,
and `foldhash` is under the Zlib licence. Default: `deny.toml` allows Zlib.
It is permissive, approved by the OSI, and compatible with shipping the
workspace under MIT or Apache-2.0. The other choice would be to replace
gossipsub, which the specification names.

## Part 15. Rulings from revision 10 of the specification

Revision 10 of the specification, dated 2026-12-15, answers the milestone 7
report. Milestone 7's code stands, with the RPC tightened. Everything in
this part is settled and is now written into the specification itself. The
public test network waits for the answers to Q95.

### R31. RPC security

Leaving TLS out of the RPC clients is right for loopback. The real risks are
other programs and web pages calling the node, and RPC that crosses a
network in plain text.

- **Cookie token.** At each start the node writes a random token to a file
  in the data directory, readable by its owner only. The full RPC refuses
  every request without it. The CLI and the apps read the file.
- **Browser attacks.** Every RPC address refuses a request whose Host header
  is not a name or address it serves, and sends no CORS headers, so a web
  page cannot reach the node through DNS rebinding or a cross-site request.
- **No plain text across a network.** `--rpc-bind` accepts loopback
  addresses only. `--rpc-public` on any other address requires a TLS
  certificate and key, given with `--rpc-public-cert` and
  `--rpc-public-key`. Otherwise it is bound to loopback behind a reverse
  proxy that holds them.
- **Remote nodes later.** When a wallet connects to a node on another
  machine, it will verify the certificate with the operating system's trust
  store or a pinned fingerprint, never with a bundled root list. Nothing
  does so in phase 1.

Two network tests are added: the RPC refuses a request without the token and
one whose Host header names another site; and a non-loopback `--rpc-bind`,
and a non-loopback `--rpc-public` without a certificate, stop the node at
start.

### R32. Three defaults of milestone 7 change

- **Q96.** Amounts in the RPC are decimal strings of wisps, not JSON
  numbers. JavaScript reads a JSON number exactly only up to 2^53, which is
  about 90 million straw, and the Barn and the wallet's interface are
  JavaScript.
- **Q99.** A `--rpc-bind` that is not loopback is refused, not warned about.
- **Q102.** `get_account` also returns the next nonce counting the pool's
  transactions, and the CLI uses it, so several sends from one address can
  wait in the pool together.

### R33. Seven defaults of milestone 7 stand

Q97, Q98, Q100, Q101, Q103, Q104 and Q105 stand as taken.

### R34. Seed servers get 2 GB of memory and 2 cores

That leaves room for the chain to grow over the test network's life. It
replaces the 1 GB that MEASUREMENTS.md first gave.

## Part 16. Questions settled by revision 10

Each of these was logged at milestone 7 with the default below. Revision 10
rules on all of them: Q96, Q99 and Q102 change by R31 and R32, and the other
seven stand by R33. The text of each is kept as it was logged.

### Q96. RPC conventions (milestone 7, 2026-12-15)

> Ruling: changed by R32. Amounts in the RPC are decimal strings of wisps, not JSON numbers.

The specification names the methods but not their form. Defaults:

- JSON-RPC 2.0, over HTTP and WebSocket on one port. The default port is
  28281, one above the peer port.
- IDs, roots and raw bytes are lower-case hex. Addresses are in their
  Bech32m text form.
- Amounts in wisps, heights, nonces and timestamps are JSON numbers. A
  JavaScript client reads integers exactly up to 2^53. At 10 straw a block,
  all the wisps that will ever exist stay below that for about 34 years.
- Difficulties and weights are 128-bit, so they are decimal strings.
- Errors: code 1 for a block, share, transaction or address the node does
  not know; code 2 for a transaction the node refuses, with the reason as
  the message; code 3 if the node has stopped; JSON-RPC's own codes for a
  missing method (-32601) or bad parameters (-32602).
- `get_block` takes a height on the best chain or a block ID. Besides the
  header fields and transactions, it reports what the block paid: its
  reward, its fees, the treasury's part, each miner's payout from the
  window, and the height those payouts unlock at. The node stores the
  rewards in the state, not by block, so this is computed again from the
  stored share chain. This lets a wallet list mining payouts without an
  address index.
- `get_account` reports the spendable balance, the next nonce, whether the
  public key is stored, and each locked bucket with its unlock height.
- `get_share_window` lists each miner in the current payout window, with
  their weight and what they would receive from the next block's miner
  pool, before fees.
- `get_pool` lists the transactions in the pool, grouped by sender, each
  sender's in nonce order.
- `submit_transaction` takes the Borsh encoding of a signed transaction, in
  hex, and returns its ID once the pool takes it.

### Q97. How far `get_transaction` looks (milestone 7, 2026-12-15)

The node keeps no index of transactions by ID, so `get_transaction` cannot
find any transaction in the whole chain. Default: it looks in the pool, then
in the best chain's last 5,040 blocks, a week. A transaction it does not
find there is reported as unknown. A wallet that has just sent a transfer
finds it this way, and older transfers appear in its history, which reads
blocks.

### Q98. What `subscribe` sends (milestone 7, 2026-12-15)

Defaults:

- `subscribe` takes no parameters and sends every event, each with a
  `type`: `share` (ID, height, whether it is a block), `block` (ID,
  height), and `best_chain` (the new best block and its height, the old
  best block, and how many blocks were undone).
- A share or block is sent once the node adds it, from any source. A
  `best_chain` event is sent each time the best block changes.
- A subscriber that falls more than 1,024 events behind misses the oldest;
  the connection stays open. It can call `get_info` to catch up.

### Q99. The RPC addresses (milestone 7, 2026-12-15)

> Ruling: changed by R32. A `--rpc-bind` that is not loopback is refused, not warned about.

Defaults:

- `--rpc-bind` is the local address: it serves every method, whatever
  address it is given. If that address is not a loopback one, the node logs
  a warning at start.
- `--rpc-public <ip:port>` opens a second address that serves the read
  methods only: `get_info`, `get_block`, `get_share`, `get_account`,
  `get_share_window`, `get_transaction`, `get_pool` and `subscribe`.
  `submit_transaction` and `get_mining_status` are not registered there, so
  a call to them gets JSON-RPC's "method not found".
- The RPC runs on its own thread, with a runtime of two worker threads. A
  call reaches the node through the same channel as the miner and runs
  between the node's networking steps.

### Q100. The wallet's key derivation, in detail (milestone 7, 2026-12-15)

Defaults, within what the specification fixes:

- HKDF is RFC 5869 with HMAC-SHA3-256, from the `hkdf` crate. The wallet
  uses its `SimpleHkdf` form, which works with any hash; `sha3` 0.12 does
  not offer what the faster form needs. Both give the same output. The test
  vectors come from Python's own `hmac` and `hashlib`, not from the crate.
- The phrase's words are checked against the English list before the
  checksum, so a mistyped word is named. Case and the spaces between words
  are ignored. Only the 2,048 ASCII English words are accepted: no Unicode
  normalization is applied.
- Address numbers run from 0. A new wallet has one address. `new-address`
  derives the next. `restore` takes `--addresses <n>` for a wallet that
  used more than one.

### Q101. The key file (milestone 7, 2026-12-15)

The phrase is never written to disk. Defaults:

- The key file holds the 32 bytes of entropy the phrase encodes, and the
  number of addresses in use, encrypted. The entropy is needed to derive
  new addresses, and storing it, rather than one key, keeps the file small.
- Argon2id runs with 64 MiB of memory, 3 passes and 1 lane, above OWASP's
  recommended minimum of 19 MiB and 2 passes. Opening a wallet takes about
  a fifth of a second. A random 16-byte salt and a random 24-byte nonce are
  drawn for every write.
- The file's header (a magic value, the format number, the Argon2 settings,
  the salt and the nonce) is authenticated as associated data. A wrong
  passphrase and a damaged file both fail to open, with one message.
- A file asking for more than 1 GiB of memory, 16 passes or 16 lanes is
  refused before Argon2 runs, so a damaged file cannot make the wallet
  allocate without limit.
- The file is written to a temporary file, then renamed over the old one.
  On Unix it is readable by its owner only. A new or restored wallet never
  replaces an existing file.
- The default path is `.scarecrow/testnet-wallet.dat` in the home
  directory, apart from the node's data, so that resetting the node keeps
  the wallet.
- The passphrase is read from the terminal without echo. For scripts and
  tests, the environment variable `SCARECROW_PASSPHRASE` gives it instead.
  An empty passphrase is refused.

### Q102. How the CLI sends and reports (milestone 7, 2026-12-15)

> Ruling: changed by R32. `get_account` also returns the next nonce counting the pool's transactions, and the CLI uses it, so several sends from one address can wait in the pool together.

Defaults:

- `send <address> <amount>` takes the amount in straw, with up to 8
  decimal places, read with integer arithmetic. The fee is the smallest the
  rules accept: the transfer's size times 100 wisps a byte. The size
  depends only on whether the transfer carries the public key, so the fee
  is known before signing. There is no option to pay more; one could be
  added if blocks fill up.
- The transfer is paid from the first address that holds the amount and
  its fee alone. The wallet does not combine addresses in one send.
- The nonce and whether the key is stored come from `get_account`. Two
  sends from one address before the first is in a block would use the same
  nonce; the second is refused by the node. The wallet does not track its
  pending transfers.
- `balance` lists each address, its spendable amount and each locked
  bucket with its unlock height, then the totals and the node's height.
- `history` reads every block from `--from <height>` (default 0) to the
  best block, and lists the wallet's transfers sent and received and its
  mining payouts with their unlock heights. Reading from genesis takes one
  call a block, which is slow on a long chain; `--from` limits it.
- `scarecrow-cli` talks to `http://127.0.0.1:28281` unless `--rpc` names
  another URL. It has no TLS.

### Q103. The miner's options (milestone 7, 2026-12-15)

Defaults:

- `--mine` needs `--address`, and `--address` and `--threads` are refused
  without `--mine`, so a mistyped command does not silently not mine.
- `--threads` defaults to half the logical cores the system reports, at
  least 1. The node's proof-of-work workers are separate (Q88).
- The miner refuses an address whose scheme is not ML-DSA-44, the one
  scheme the wallet signs for (ML-DSA-87 since Q135). It checks this when the
  options are read, before the node starts.
- The miner uses RandomX's fast mode, which needs about 2 GB of memory for
  its dataset, as at R29's measurement. The dataset is rebuilt when the key
  changes.
- `get_mining_status` reports the hash rate over the last minute, the
  shares and blocks found since start, and the estimated payout: what the
  miner's address would get from the next block if it came now, from its
  weight in the current window. On a node that does not mine, it reports
  zeros and `mining: false`.

### Q104. Fuzzing runs apart from `ci/check.sh` (milestone 7, 2026-12-15)

The specification asks for fuzz targets for the block, share, transaction
and network decoders. libFuzzer, through `cargo fuzz`, needs nightly Rust,
and the workspace is pinned to a stable release. Defaults:

- The targets are in `fuzz/`, outside the workspace, and run with
  `ci/fuzz.sh [seconds per target]`. `ci/check.sh` does not run them.
- Each target requires that decoding never panics, and that whatever
  decodes encodes back to exactly the same bytes, so that nothing has two
  encodings and so two IDs. The network target reads requests and
  responses through the node's own codec, length prefix included, and
  parses the peer addresses in a response.
- The fuzzer starts from seeds in `fuzz/seeds/`: real blocks, shares,
  transactions and sync messages, written by an ignored test in `sc-net`. A
  test in `ci/check.sh` checks that every seed still decodes, so a change
  to an encoding is noticed.
- Gossip carries the same encodings as the block, share and transaction
  targets, so it has no target of its own.

### Q105. Portability (milestone 7, 2026-12-15)

The specification asks that Linux-only code be avoided and every place with
no portable option logged. Review at milestone 7:

- The node, the miner, the RPC and the wallet use the standard library,
  `tokio`, `libp2p`, `redb`, `getrandom` and `rpassword`, which all support
  Linux, macOS and Windows. Default paths come from `std::env::home_dir`.
- The key file is made readable by its owner only on Unix. Windows has no
  such mode bits; a file in the user's profile is private to the user by
  default. This is the one place the wallet differs by platform.
- The measurement program reads `/proc` and runs on Linux only (Q94). It is
  not part of the node or the wallet.
- The `ci/` scripts are POSIX shell. On Windows they need a POSIX shell such
  as Git Bash.
- Only Linux was built and tested. macOS and Windows builds are not checked
  by anything yet.

## Part 17. Rulings from revision 12 of the specification

Revision 12 (2026-12-15) ruled on the questions revision 10 left, and
described the launch of the public test network. Q106, Q107, Q108 and Q110
stand.

### R35. WebSockets from other sites stay allowed, with a limit

`--rpc-public` holds at most 8 WebSocket connections from one IP address and
256 in all. Settles Q109. Built in `rpc_server`, as Q113 describes.

### R36. `get_pool` lists a summary, in pages

It returns each transaction's ID, sender, recipient, amount, fee and size, in
pages of at most 500, ordered by fee per byte. `get_transaction` gives a
transaction in full. Settles Q111. Q114 has the form.

### R37. A share's nonce is a decimal string

Every 64-bit field of the RPC that can pass 2^53 is a decimal string. Heights
and timestamps stay numbers. Settles Q112. Q115 lists the fields.

### R38. The launch

The specification gives the steps. Those that touch this repository:

- The seeds are `51.222.73.158:28280` and `107.175.213.57:28280`, the built-in
  default of `--seed`. They are the only real addresses the repository holds.
- A seed on a machine with other services is kept apart from them. The node's
  connections leave from the address it listens on (Q117).
- `scarecrow-release` signs and verifies the checksums of a release (Q118).
- Releases are built reproducibly, for x86-64 Linux (Q119).
- The history is searched before the first push (Q120).

## Part 18. Questions settled by revision 12

The text of each is kept as it was logged.

### Q106. How the token travels (revision 10, 2026-12-15)

R31 names a token in a file, but not the file or how a request carries it.
Defaults:

- The token is 32 bytes from the operating system's random source, written
  as 64 hex digits to `rpc-cookie` in the data directory. Each start writes
  a new file and renames it into place. The file stays when the node stops,
  and the token in it is then worth nothing.
- A request carries it as `Authorization: Bearer <token>`, over HTTP and at
  the start of a WebSocket. A request without it gets HTTP status 401, and
  one with the wrong Host header gets 403, before the RPC reads either.
- The node writes the file only after it has opened the database, so a
  second node started on the same directory fails without replacing the
  first node's token.
- The JavaScript of a web page cannot set that header on a WebSocket. An app
  whose interface is a web page must therefore hold the connection in its
  own native part, which also keeps the token out of the page.
- On Unix the file is readable by its owner only. Windows has no such mode,
  as for the key file (Q105): the default data directory is in the user's
  profile, which is private by default.

### Q107. Which names a public address serves (revision 10, 2026-12-15)

R31 refuses a Host header that is not a name the address serves, but no
option names them. Defaults:

- On a loopback address: `localhost` and every loopback address, with any
  port.
- With a certificate: also the names and IP addresses the certificate is
  for, wildcards included. The check is the one a TLS client makes, from
  `rustls-webpki`.
- A reverse proxy in front of a loopback address must therefore send a
  loopback Host header to the node. nginx does so by default when
  `proxy_pass` names the loopback address. Caddy needs `header_up Host
  {upstream_hostport}`.

### Q108. TLS on the public address (revision 10, 2026-12-15)

Defaults:

- TLS 1.3 only, through `rustls` on the `aws-lc-rs` the node already uses
  for signatures, so no second cryptography library is added for it. Every
  current browser speaks TLS 1.3.
- The certificate file holds the PEM chain, the server's own certificate
  first. The node reads both files once, before it starts, and stops if they
  cannot be read or do not belong together. A renewed certificate takes a
  restart.
- Either option without the other, or both without `--rpc-public`, is
  refused. With a certificate, a loopback `--rpc-public` speaks TLS too.
- `jsonrpsee`'s server has no TLS, so `rpc_server` accepts the connections
  and hands them to it, for all the addresses alike.

### Q109. A web page can open a WebSocket to the public address (revision 10, 2026-12-15)

The Host check and the missing CORS headers stop a page of another site from
reading HTTP answers. Browsers do not apply CORS to a WebSocket, so such a
page can still open one to `--rpc-public` and read what it serves. The full
RPC is not affected, because it needs the token. Default: this is allowed.
The address serves public chain data to anyone, it is off by default, and an
explorer's own page may be served from another name. What a page could learn
is that this computer runs a node, its peer count and its pool. Refusing a
WebSocket whose Origin header names another host would close it.

**Ruled in revision 12:** allowed, with a limit on WebSockets. See R35 and
Q113.

### Q110. How the CLI finds the token, and sends again (revision 10, 2026-12-15)

Defaults:

- `scarecrow-cli` gains `--data-dir <path>`, the node's data directory, to
  find the token. It defaults to `.scarecrow/testnet` in the home directory,
  as the node's own does.
- `--rpc` takes an `http://` URL of a loopback address only. With any other,
  the CLI would send the token across a network in plain text.
- `get_account` gives the new value as `next_nonce`, beside `nonce`, which
  stays the nonce in the state after the best block. A transfer carries the
  public key exactly when `next_nonce` is 0.
- A balance does not show what the sender's transfers in the pool will take.
  The CLI still picks the first address whose balance covers the amount and
  fee. If the node refuses the transfer, the CLI tries the next address that
  could pay, and reports the node's reason if none is left.

### Q111. `get_pool` fails on a very full pool (revision 10, 2026-12-15)

Found while revision 10 was applied. `jsonrpsee` limits an answer to 10 MB.
`get_pool` returns each transaction in full, in hex, so past about 1,800
waiting transfers it answers with an error instead of the list. The pool
holds up to 16 MB, about 6,000 transfers. Nothing in this repository calls
`get_pool`, but the Barn will. Default: unchanged, because the fix changes
the method's form. The simplest is to leave `raw` out of `get_pool`:
`get_transaction` returns it for any one transaction.

**Ruled in revision 12:** see R36 and Q114.

### Q112. A share's nonce is still a JSON number (revision 10, 2026-12-15)

R32 changes amounts only. The `nonce` of a share, in `get_share` and
`get_block`, has the same weakness: it is any 64-bit number the miner chose.
This node's miner counts up from 0, so its nonces stay small, but another
miner's may pass 2^53, and JavaScript would then read it wrongly and could
not compute the share's ID again. Default: unchanged. A decimal string, as
for amounts, would fix it. An account's nonce counts transactions and stays
small.

**Ruled in revision 12:** a decimal string. See R37 and Q115.

## Part 19. Rulings from revision 13 of the specification

Revision 13 (2026-12-15) ruled on the progress report, while the dress
rehearsal ran. None of its rulings touches the rehearsal. Q88 to Q94, Q113 to
Q116, Q118 and Q119 stand.

### R39. The starting difficulties stay

60,000 for blocks and 5,000 for shares, after the first hours of the
rehearsal. With more than about 500 hashes a second the first 60 blocks come
faster than one in two minutes, and block 61 corrects it.

### R40. The source address stands, and the guide says so

Q117 stands. `docs/running-a-node.md` says when a node opens no IPv6
connection. Q124 has the wording.

### R41. Private words stay private

Q120 stands. The file of private words goes into no repository, build or
report, and into no backup that leaves the machine.

### R42. A reward is spendable from the block after its unlock

Q122 stands. The wallet counts coins as spendable once the block that unlocks
them is the best block, as the pool does, so the pool never refuses what the
wallet offers. `scarecrow-cli` already took the balance from the state after
the best block. It now also shows the height from which a locked amount can be
spent. The consensus rule is unchanged: a block at the unlock height may spend
the coins.

### R43. The main network prunes empty state entries

Q123 stands for the test network. A seam for later phases: the main network,
with its new genesis, removes the key of a state entry when the entry goes.

### R44. The release key is published in several places

The public key is in the README, in `release/scarecrow-release.pub`, on the
website and, at launch, in the announcement, so that a change to one of them
shows. `SECURITY.md` says that the signing library has not been audited.

## Part 20. Questions settled by revision 13

The text of each is kept as it was logged.

### Q88. How proof of work is checked off the event loop (revision 9, 2026-12-15)

R27 moves proof-of-work checks to worker threads. Defaults:

- The node first runs every rule that needs no hash. It then sends the job
  to the workers and goes on with its networking. When the hash comes back,
  the node finishes the share rules with it and adds the item. The share
  rules check that the hash is for that share and under the key the rules
  require, so a hash from a worker cannot be used for another share.
- The node uses half the cores for its workers, at least one and at most
  four. The workers share one RandomX cache per key, so more workers cost
  little memory: about 2 MB each beyond the 256 MB cache. `scarecrowd` has
  no option for the number: `--threads` belongs to the miner.
- A share or block from gossip gets its verdict, and is passed on, once its
  hash is known. Gossip now holds a message 30 seconds, not 2.5, so that
  the verdict comes in time even when the workers are busy with sync. A
  gossip item that waits for a missing parent is given "ignore" at once, as
  at milestone 6, and published by the node when it is added.
- A share or block this node mined is checked the same way before it is
  published, because peers ban a node that sends a failed proof of work.
  `submit_share` and `submit_block` therefore return the ID once the cheap
  rules pass, and the item is added a moment later.
- When a ban takes effect, the banned peer's checks still queued are
  cancelled. Further failures from a peer already banned do not ban it
  again.
- The node's count of proof-of-work checks now counts hashes computed.

### Q89. Sync computes hashes ahead, and each once (revision 9, 2026-12-15)

Checking shares one at a time, each waiting for its parent, would use one
worker however many there are. Defaults:

- Header sync computes the hashes of a batch of headers on all the workers
  at once, after the checks that need no hash. The blocks are requested
  once all the hashes are back and good.
- A share that arrives in answer to a request has its hash computed at once
  if the block its candidate names is known, before its parent is added.
- A hash computed ahead is kept, up to 8,192 of them, and used when its
  share's turn comes. A block therefore has its hash computed once during
  sync, not twice as Q74 described.
- A hash computed ahead is computed before the cheap rules run on its share.
  Only shares and headers the node asked for are hashed ahead, so a peer can
  cause at most one request's worth. (This was not so: nothing checked that
  an answer was what was asked. Q151 makes it so, and narrows what is hashed
  ahead.)
- No new sync request goes out while hashes from the last one are still
  being checked, so that a slow machine is not sent the same shares again.

### Q90. What an address ban covers (revision 9, 2026-12-15)

R27 extends a ban to the peer's IP address, or its /64 prefix for IPv6.
Defaults:

- The address is the one the connection came from, or the one dialed. If
  the peer has already disconnected, the node uses the address it last had,
  from a list of the last 1,024 peers that left.
- An IPv4 address written as IPv6 counts as the IPv4 address.
- A ban closes the connections of every other peer on that address, refuses
  new connections from it, and stops the node from dialing it.
- Loopback addresses are never banned by address. A node behind a shared
  address, such as a carrier's NAT, is banned with the peer that failed.
- The stored bans are keyed by peer ID or address, so the storage format
  becomes 3 and a milestone 6 database is refused. Delete the data
  directory to start again.
- The test of R27 needs an IPv4 address on the test machine that is not
  loopback. It finds one by connecting a UDP socket to a documentation
  address, which sends nothing, and fails with a plain message if there is
  none.

### Q91. How transactions return after a reorganization (revision 9, 2026-12-15)

R27 returns to the pool the transactions of blocks that a reorganization
undoes. Defaults:

- After the best block changes, the node walks back from the old best block
  to the first block that is also on the new chain. The blocks it passes
  were undone.
- Their transactions and those already in the pool are inserted again, each
  sender's in nonce order, against the new best state. Those that are no
  longer valid are dropped, for example those the new chain includes.
- Returned transactions are not sent to peers again. Peers saw them when
  they were first sent.

### Q92. The listen address (revision 9, 2026-12-15)

R27 adds `--listen <ip:port>`. Defaults: the value is an IPv4 address and
port, or an IPv6 address in brackets and a port, such as `[::]:28280`. Host
names are refused. With no `--listen`, the node listens on port 28280 on
every IPv4 interface, as at milestone 6. Listening on IPv6 too takes
`--listen 0.0.0.0:28280 --listen [::]:28280`.

### Q93. The mining loop comes before the measurement (milestone 7, 2026-12-15)

R29 asks for a node's memory and CPU while it follows local miners, before
other milestone 7 work. `scarecrowd` could not mine yet. Default: the loop
that mines on a running node was written first, in the `sc-node` library
(`mining`), and the measurement runs two mining nodes with it.
`scarecrowd --mine` uses the same loop. The loop takes the pool's
transactions, highest fee per byte first and each sender's in nonce order,
and builds a new template when the best share, the best block or the pool
changes. It checked for a change after each batch of 256 hashes a thread;
since Q180 it looks every 0.1 s.

### Q94. The measurement program runs on Linux only (milestone 7, 2026-12-15)

The portability rule asks that every place without a portable option be
logged. Default: the measurement program, `crates/sc-node/examples/measure.rs`,
reads a process's peak memory and CPU time from `/proc`, which only Linux
has. The standard library offers no portable way to read another process's
memory. It is a tool for sizing seed servers, which run Linux, and no part
of the node or the wallet depends on it.

### Q113. How WebSockets are counted (revision 12, 2026-12-15)

R35 gives the two limits. Defaults:

- An IPv6 address counts as its /64 prefix, and an IPv4 address written as
  IPv6 counts as IPv4, as bans do (Q90).
- Connections from a loopback address count toward the 256 only. Behind a
  reverse proxy every client comes from one, so the limit of 8 would be on
  all of them together. Such a proxy has to limit its own clients.
- A WebSocket over either limit is refused with HTTP status 429 before it
  opens. Plain requests are not counted, and 100 of them at once are still
  answered beside 256 WebSockets.
- The server pings each WebSocket every 30 seconds and closes one that does
  not answer. Without that, a client that vanished would hold its place for
  good.

### Q114. The form of `get_pool` (revision 12, 2026-12-15)

Defaults: the one parameter is the page, from 0, and 0 if left out. The
answer holds `total`, `page`, `pages` and `transactions`. Equal fees per byte
are in the order of their IDs. A page past the last is empty. The pool may
change between two pages, so a transaction can be seen twice or missed; an
app that needs a full picture subscribes, or asks again.

### Q115. Which RPC fields are strings (revision 12, 2026-12-15)

R37's rule, applied to every field: amounts, the nonce of a share, the
difficulties and the total work are strings. Heights, timestamps, days, an
account's nonce, sizes, counts and the hash rate are numbers. An account's
nonce counts the transactions it has sent, and none of the others can come
near 2^53.

### Q116. `--seed` replaces the built-in seeds (revision 12, 2026-12-15)

The specification makes the two seeds the default for `--seed`. Default: as
for any default, naming a seed replaces both. A private network, or a test on
one machine, then never calls the public seeds. There is no option for no
seeds at all: the first node of a private network names any seed, such as its
own address.

### Q117. Which address a connection leaves from (revision 12, 2026-12-15)

The specification asks that seed 1's outgoing connections leave from the
address it listens on, through libp2p's port reuse or by binding the source
address. Port reuse does not do it: libp2p's TCP transport takes the port it
listens on but binds the address to 0.0.0.0, so the system picks the
machine's main address. The node therefore binds the source itself, in
`sc-net::transport`. Defaults:

- With no `--listen`, or with one on every address, nothing changes.
- When `--listen` names an address, connections of that family leave from it,
  on a port the system picks, or fail.
- When every `--listen` names an address and none is IPv6, the node opens no
  IPv6 connection, and the other way round. Otherwise the machine's own
  address of that family would show.
- Loopback addresses are left out of this, on both sides.

A node that dials this way does not use port reuse. That only matters for
hole punching, which the node does not do.

### Q118. Release keys and signatures (revision 12, 2026-12-15)

The specification names the algorithm and the three commands. Defaults:

- Each signature covers the context string `scarecrow/release/v1`, as the
  chain's signatures have theirs, so a signature made for anything else does
  not pass for a release.
- The public key file is 64 hex digits. The signature file is the 7,856 bytes
  FIPS 205 gives, named after the signed file with `.sig` added.
- The secret key file is encrypted under a passphrase the way the wallet's
  file is, by the same code (Q101). An empty passphrase is refused.
- Signing uses fresh random bytes, as FIPS 205 recommends, and the tool
  verifies each signature before it writes it.
- `create-key` never replaces a file.
- The library is `slh-dsa`, which has not been audited. A mistake in it could
  let a false signature pass. NIST's vectors check it, and the checksums can
  also be compared with a build of one's own.

### Q119. How a release is built (revision 12, 2026-12-15)

Defaults:

- The image is the official Rust image on Debian 12, by digest. Its glibc is
  2.36, so the binaries need that version or an older one, depending on what
  they call: Debian 12 and Ubuntu 24.04 run them.
- `release/build.sh` works with podman or docker. The source goes into the
  container as a copy of the commit, and nothing of the machine is mounted.
- CMake comes from Kitware's release, checked by SHA-256, because Debian's
  packages change over time.
- The archive holds the three programs, the README, both licences and the
  licence texts of every library linked in, which their licences ask for.
- `SHA256SUMS` lists the archive.
- CI builds the release twice and compares the bytes. The check for paths
  also looks for the names of the machine and its user, unless the name is a
  word the source itself uses.

### Q120. The search before the first push (revision 12, 2026-12-15)

`ci/scan-history.sh` searches the content, message, author and committer of
every commit for home directories, email addresses, IP addresses and
trailers. `ci/check.sh` runs it each time. Private words, such as the names
and domains of a machine's owner, cannot be in the repository, so they are
given in a file outside it. The search reads text: a name inside a picture or
an archive would escape it, and the repository holds neither.

### Q121. No transfer can confirm within the dress rehearsal (revision 12, 2026-12-15)

The rehearsal runs 24 hours on a throwaway genesis, and a transfer must
confirm in it. The only coins are mining rewards, and the reward lock holds
each for at least 7 days: the first unlock is at block 5,760, and 24 hours
bring about 720 blocks. **Needs an answer.** Suggested: the rehearsal runs a
build from a branch that is never merged or released, with the throwaway
genesis note and `LOCK_BUCKET_BLOCKS` at 30 instead of 720. The first rewards
then unlock at block 240, after about 8 hours. Everything else stays as it
will launch. Default until then: nothing is changed.

**Answered 2026-12-15:** the Farmer approved the suggestion, on a local branch
that is deleted afterwards, with a chain ID and protocol names of its own.

### Q122. A reward can be spent one block after it unlocks (revision 12, 2026-12-15)

Found while the rehearsal was prepared. The rules let a reward be spent in the
very block that releases it. The pool checks a transfer against the state
after the best block, before the next block's release, so it refuses a
transfer that needs a reward the next block unlocks. The wallet sees the same
balance. With this software such a transfer therefore goes in one block later,
about two minutes, although a block that holds it earlier is valid and
accepted. Default: unchanged. Checking against the state after the next
block's release would close the gap, at the cost of a pool that depends on the
height as well as the state.

### Q123. The key of every state entry is kept for good (revision 12, 2026-12-15)

Found while the rehearsal was prepared. `tree_key_preimages` maps the hash of
a key in the state tree to the key itself, and pruning never removes a row. A
lock bucket has a key of its own for each miner and day, so the database keeps
about 100 bytes per miner per day after the bucket is released. No state root
depends on it. Default: unchanged, because the growth is small beside the
shares, which are kept as well.

## Part 21. Open questions

Each question states the default in force.

### Q95. The public network's start time and genesis note (milestone 7, 2026-12-15)

> Ruling: to-agent/0023 takes the Bitcoin block at T minus 24 hours, not one hour before T, because the wallet is built with it. The strawpaper says the same. Each release candidate sets the timestamp and the note on its own branch; `main` has rc.4's. The test network's come with its start.

Revision 12 names the seeds and how the rest is chosen: the start time T is
announced at least three days ahead, once the dress rehearsal passes, and the
Bitcoin block is the newest with at least 6 confirmations one hour before T.
**Still needs an answer: T.** Until launch day the genesis stays as it is:
2026-12-14 00:00 UTC, with the note `Scarecrow test network, phase 1.`

### Q124. When a node opens no IPv6 connection (revision 13, 2026-12-15)

R40 asks the guide to say that a node with no IPv6 listen address makes no
IPv6 connections. That holds only for a node whose `--listen` names an
address, as Q117 describes. A node with no `--listen` listens on every IPv4
address, hides none, and may open an IPv6 connection to a peer. Default: the
code is unchanged, and the guide describes both cases. Making the sentence
true of every node would cut an ordinary node off from peers that have only
IPv6.

## Part 22. The changes the apps need

"Scarecrow apps handoff", revision 2, asks for four changes in this
repository, as its milestone A1. Each entry states the default in force.

### Q125. What `start_mining` does beyond its one line (A1, 2026-12-15)

The page gives `start_mining` an address and a thread count, and no more.
Defaults:

- It answers at once, with the mining status. The miner needs some seconds to
  build its dataset before the first hash.
- While the node mines, the same settings change nothing and other settings
  replace the miner. `stop_mining` is no error when nothing mines.
- `stop_mining` answers at once too. The miner ends after its batch of hashes,
  or once a dataset it is building is complete. A new miner waits for the old
  one to release its memory, so there are never two datasets.
- It refuses an address the wallet cannot sign for, no threads, more threads
  than the machine has, and a machine without the memory, with the new error
  code 4. `--mine` starts without the last two checks, as before. (Q160
  changed this: `--mine` makes the same checks, and the node does not
  start.)
- `get_mining_status` has a new field, `error`: why the miner ended, if it did
  so by itself. Until now such a miner was still reported as running.
- It does not wait for the node to be synced. The wallet decides that, as its
  page says.

### Q126. What the new fields of `get_info` mean (A1, 2026-12-15)

- `clock_warning` is true while more than half of the last 20 shares from
  peers are over 30 seconds ahead of this machine's clock, the rule behind the
  warning in the log.
- "Which RandomX mode is in use" can mean two things, so there are two
  fields. `randomx_mode` is `fast` while the node mines and `light` otherwise.
  `randomx_jit` says whether RandomX compiles its programs, without which a
  node hashes about 18 times slower.
- `enough_memory_to_mine` compares the memory that is free now with 2,400 MB:
  the dataset, the cache it is built from, and the threads' own. Memory a
  miner already holds counts as enough, and the answer is null where the
  system does not say. A limit set on the process alone, such as systemd's
  `MemoryMax`, is not seen.

`get_info` is a read method, so a public RPC address shows these fields too.
They tell a stranger nothing that helps against the node.

### Q127. Private files on Windows (A1, 2026-12-15)

The page asks for an access control list on the key file. Defaults:

- The list has one entry: full control for the user who runs the program. The
  folder's own entries are not inherited. Administrators can still take the
  file over, as root can on Unix.
- The entry names the user, not the file's owner, because Windows may make the
  group of administrators the owner of what an administrator creates.
- The RPC token gets the same list. It now lets its holder redirect the
  mining rewards.
- The calls come from `windows-sys`, Microsoft's own library, since 2026-12-17
  (ruling). Before, they came from `windows-permissions`, whose last release is
  from 2021. `windows-sys` needs `unsafe`, so one module of `sc-private-file`
  may use it: six calls, each with its reason beside it.
- The test reads the list back with Windows' own `icacls`.

### Q128. What the Windows build needed (A1, 2026-12-15)

- RandomX is built by Visual Studio from the same pinned source, with the salt
  as its one change. `h2inc.ps1`, also from that source, hands the constants to
  Visual Studio's assembler.
- The programs carry the C runtime, so they start on a machine without Visual
  C++'s.
- Files are checked out as committed, without Windows line ends
  (`.gitattributes`).
- A test that kills a mining process waits for its first block now. On a slow
  disk the process was killed before it had made any, and the test took that
  for lost work.
- The shell scripts in `ci/` run on Linux only. Windows runs the lints, every
  test, and the slow tests with the real RandomX.

### Q129. Windows builds can be repeated, with one condition (A1, 2026-12-15)

Two builds of one commit on GitHub's Windows runner give the same bytes, and
CI compares them each time. The condition is the version of Visual Studio:
there is no image of it to pin, and GitHub updates the one on its runners. The
build therefore prints the versions it used. To repeat a release, someone
needs the same ones. The folder is always `C:\scarecrow-build`. Default: the
release notes name the version of Visual Studio.

Added 2026-12-27, a second condition, found and removed. 4 of about 330 builds
of version 0.1.1 came out different, all four with the same bytes. On Windows,
`aws-lc-sys` compiles its C code under the short name of its folder.
`aws-lc-rs` and `aws-lc-sys` both shorten to `AWS-LC~`, and Windows numbers
such names in the order the folders are made. Cargo makes them as the downloads
finish, so the library's error texts named `AWS-LC~2.0` in most builds and
`AWS-LC~1.0` in a few. The programs' code was the same in all of them. What
version 0.1.1 publishes is what all the other builds gave.

Default: `release/build-windows.sh` maps the short name to the same text as the
long one, so the number no longer matters, and neither does a volume without
short names. `release/check-short-names.py` stops the build if a short name is
in a program all the same, or if the library's folder is not named as expected.
Making the folders in a fixed order was the other way. It rests on how cargo
works inside, which may change. Switching short names off worked too, but needs
an administrator and changes a setting of the machine.

`scarecrow-release` is not in the Windows archive, because the page names
`scarecrowd` and `scarecrow-cli` only. It can be built from source there.
(Changed by Q162: it is in the archive now, and the archive is in the signed
list.)

### Q130. RandomX's compiler on Apple silicon (A1, 2026-12-16)

The finding: RandomX v1.2.3's JIT compiler gives right hashes on Apple
silicon, as far as one machine can show. Nothing is released for macOS until
the page rules on it.

The machine was GitHub's `macos-26` runner: macOS 26.7.3 on a virtual Apple
M1. `macos-15` was asked for as well, and GitHub had no machine free.
`.github/workflows/apple-silicon.yml` repeats the check by hand.

- RandomX's own tests pass, from the unchanged source. Three of its tests do
  not apply to this processor and were skipped.
- Its benchmark, with the full dataset, the compiler and `--secure`, gives the
  same result over 10,000 hashes as on x86-64:
  `aac101905c037428abc2b21e5a5dbf4a520c38a400448c288113b84728bffb54`.
- The node's own RandomX tests pass. One compares the compiler with the
  interpreter on 1,024 inputs.
- The miner's tests with the real RandomX pass, and one mines a block.
- Three threads of that runner made 684 hashes a second.

What it does not show: newer Apple processors, a machine that is not virtual,
and the rest of the node, whose other tests were not run on macOS.

RandomX has one later fix for ARM64 that v1.2.3 lacks (pull request 366): in
light mode the compiled code reads below the stack pointer. Its authors say
that macOS is not affected. Linux on ARM64 can be, so a release for that
system would need the question asked again.

### Q131. The node's port, when it is taken (A4, 2026-12-16)

When another program used the port, the node said that it did not start and
nothing more, because libp2p leaves the reason to the cause of its error. The
node now names the address and the reason.

Two nodes of one user are another case. On Linux and macOS, libp2p shares the
port between them, and both start. Each then gets some of the connections from
outside. Default: this stays as it is. Nothing breaks. The sharing also let the
node's own connections leave from its port, a small help to be reached behind a
router, which Q138 gives up.

### Q132. A node far behind does not ask for the newest shares (A4, 2026-12-16)

Every few seconds a node asked a peer for its 16 newest shares, also while it
still lacked most blocks. Those shares build on blocks it did not have, so
they waited, and it fetched the shares behind them too, up to the limit of
4,096. Each block that sync added then tried all of them again. A new node
took a chain of 6,450 blocks at about 5 blocks a second, with one core busy
and no hash to compute. Now it asks only peers that are not ahead of it in
blocks, as it already did for the share chain, and takes about 260 a second.
This changes no rule of the chain and no message between nodes.

### Q133. Finding a block by its height (A4, 2026-12-16)

The node found the block at a height by walking back from the best block. On
a chain of 6,450 blocks the first blocks took 4 ms each, and whoever reads the
whole chain, as the Barn and the wallet do, pays for the square of its length.
The index knows the blocks at each height. Where there is one only, it is on
every chain that reaches higher, so the walk now starts there. The answer is
the same, and a test compares the two on a chain with branches.

### Q134. The answers to `--version` and `--help` (A4, 2026-12-16)

Both programs printed them as errors and ended with a failure, which stopped a
script that only asked for the version. Default: they go to the standard
output, and the program ends with success. Wrong options are still errors.

### Q135. Accounts sign with ML-DSA-87 (revision 14, 2026-12-17)

In November 2026 a theoretical attack on the lattice problems behind ML-DSA was
published. It breaks nothing, but the Cryptography Incident Review Group advises
the highest level an application can support, and Scarecrow can afford it. So
before the test network starts:

- ML-DSA-87 is the only account scheme, with scheme ID `0x03`. `0x01`, which was
  ML-DSA-44, is an unknown scheme like any other: the signature check, the
  recipient rule, the pool, the miner and the wallet refuse it. The table of
  schemes stays, so that another can be added as a row.
- The libraries are the same two at the same versions, and NIST's and
  Wycheproof's vectors for ML-DSA-87 pass in both.
- The wallet's salt is `scarecrow/wallet/v2`. The same 24 words give other keys
  than before, and other addresses. The first scheme was used in rehearsals only.
- A public key is 2,592 bytes and a signature 4,627. An address's first transfer
  is 7,324 bytes and costs 0.007324 straw, later ones 4,728 bytes and 0.004728.
  The limit of 8,192 bytes a transfer stays: 868 are left.

Two things beside the ruling:

- The genesis block does not change. The only address in it is the treasury's,
  whose scheme is `0x00`. The start time will change it (Q95). Until then, a node
  built before this change connects to one built after it, and they part at the
  first block with a transfer.
- The wallet left it to the node to refuse a recipient whose scheme the chain
  does not accept. Now it says so itself, before it signs.

The reorganization across an unlock that revision 14 asks for again is a test of
`sc-wallet` now, and CI runs it: three nodes, the wallet sending, and the real
lock of seven days. The stand-in for RandomX makes its 5,760 blocks in seconds,
so no build with a shorter lock was needed.

### Q136. Old data need not wait for the disk (2026-12-17)

Storing one block takes 4 flushes and about 45 pages of 4 KB all over the file.
A good SSD does not notice. A cheap server's disk or a hard disk needs about a
tenth of a second, so a node that had to catch up by days stored blocks more
slowly than it checked them.

Ruled:

- A commit may skip the disk only when the share or block it stores has a
  timestamp more than 1 hour behind the node's clock. No peer has a say in it.
- Everything is written out at every 60th such commit, and 5 seconds after the
  oldest one that waits. A timer sees to that, so a sync that stalls leaves
  nothing hanging.
- Everything else waits for the disk as before, and takes along what waits: new
  shares and blocks, the peer list and the bans. What the node mined is on disk
  before any peer hears of it. A clean stop writes everything out.
- What is written out keeps the two-phase commit.

A crash loses the commits since the last one written out, never part of one. The
node fetches them again.

Tests: a simulated disk loses power after each of 180 shares, with none, all
or a random part of the unflushed writes on it. The chain opens whole every time,
with nothing new lost. A real node over what such a disk kept syncs on to the
same tip. The test that kills a node 20 times also runs with old data only.

### Q137. Nodes of another genesis (2026-12-17)

The handshake compares the chain ID, and the test network keeps chain ID 2
through every start. A node left over from a release candidate, or built from
older code, was taken for a peer. Neither side took anything from the other, but
the two disconnected and reconnected twice a second for as long as both ran.

Default: the gossip topics and the sync protocol name the first 8 bytes of the
genesis ID after the chain ID. A peer that does not speak the sync protocol is
dropped at once, as before, and dialled again less and less often. No message,
rule or stored data changes.

### Q138. The port a node dials from (2026-12-17)

libp2p dials from the port that the node listens on. When such a connection
closes, the system blocks that pair of ports for up to some minutes. Linux
answers the next dial with an error on which libp2p takes another port. Windows
answers with a different one, and the dial fails. Twice on GitHub's Windows
machines, local nodes did not find each other again within 30 and 60 seconds. A
Windows node whose connection to a seed ends would wait in the same way.

Default: every dial leaves from a port the system picks. A node that listens on
a named address, such as the seeds, did so already. The handshake carries the
listening port, so no peer needs to read it from the connection. Libp2p shares
the port to get through home routers, which this node does not try. Only the port
is left to the system, never the address: what Q117 says still holds.

### Q139. A miner works only with the network (2026-12-18)

A node that mined with `--mine` began at once, without a look at its peers. A
node of an older candidate met the seeds, failed every handshake (Q137), and
mined a chain of its own for hours while its owner believed it worked.

Default: the miner begins once the node has a peer on its network, one whose
handshake arrived, and has caught up once. With no such peer for 2 minutes it
pauses, and it goes on by itself once a peer is back and the node has caught
up again. If a peer claims a higher block and nothing new arrives for 10
minutes, it begins anyway, so that no single peer can hold it back.
`--mine-alone` mines without peers, for private networks and tests.
`get_info`'s `peers` counts peers on the network only. The node logs its
genesis at the start, warns after 30 seconds without a peer, and says once a
minute what the miner does.

The limit: if both seeds are down, a miner whose node knows no other node
pauses until one is back. That is better than each mining a chain that is
thrown away, and a reason to want nodes with port 28280 open.

### Q140. The words must be seen, and a double click must not vanish (2026-12-18)

A tester said that `scarecrow-cli new-wallet` showed no words. However it
came about, somebody who never saw them believes he has a wallet, and loses
it with the file. Defaults (ruling):

- `new-wallet` stops after the 24 words and asks for Enter: "Write these 24
  words down now. They are shown only once. Press Enter when you have them."
  Only then does the address appear. With no terminal at its input, as in a
  script, it does not wait.
- `new-wallet` and `restore` end with the addresses, the wallet file's place
  and "Without the 24 words, nobody can restore this wallet."
- On Windows, a program started with a double click gets a console of its
  own, which closes the moment it ends. When `scarecrowd` or `scarecrow-cli`
  is alone in its console and ends with help or an error, it says that it
  runs in a terminal, names the download of the wallet with a window, and
  waits for Enter. A node that runs stays open as before. The question goes
  to Windows (`GetConsoleProcessList`), from the module of `sc-private-file`
  that holds the workspace's calls to Windows (Q127).
- GitHub's Windows machine starts both programs that way and keeps a picture.

Found on the way: `ci/check-release-starts.sh` ended with `! grep`, which
`set -e` never stops on, so it never proved that the release's node hashes.
It does now, with `--mine-alone` (Q139).

### Q141. What the node tells the wallet about its peers and traffic (2026-12-18)

The designer's ruling (the wallet's Node screen and its field): the local
RPC answers more. None of it is on `--rpc-public`, and nothing touches
consensus or what nodes say to each other. Defaults:

- **Bytes on the wire** are counted on each TCP connection below the
  encryption, so that a peer's bytes a second and the totals are what the
  network carries. **Bytes by kind** (shares, blocks, transfers, catching
  up) are counted where the node handles a message. What gossip passes on is
  the message's size times the peers it goes to: close, not exact. The rest
  of the wire is the handshake, peer lists, encryption and gossip's own
  messages.
- Totals are kept by quarter hour for two days, in memory. The wallet sums
  them from its own midnight, in whatever time zone it runs; a zone that
  differs from UTC by a quarter hour's fraction is not a case.
- A peer's **answer time** is that of its last handshake, which asks it for
  no work and comes every 5 seconds.
- **The upload limit** (Q158 changed this: every answer now keeps to it,
  shared fairly between peers) holds back only answers to catch-up requests: headers,
  share chains, and batches of more than one block or share. A single block
  or share asked for is part of something new and goes at once, and so do
  the node's own shares and blocks and what gossip passes on. An answer that
  would wait more than 15 seconds is refused instead; a refusal is no offence,
  and the peer asks another node within its 30 seconds. The limit is not kept
  across a restart: the wallet sets it at each start.
- **A ban by hand** lasts a day, like the node's own, and covers the peer ID
  and its address. It is stored with the others, with one more byte that says
  who decided it; bans stored before have no such byte and read as the
  node's own. Lifting one lifts that target only, so a peer banned by address
  and ID needs both lifted.
- **The window at a past height** walks back from the lowest height above it
  that holds a single share, which is on every chain that reaches higher. The
  best chain's shares are never pruned, so every height can be asked. The
  work is one window of 2,160 shares and the walk back.
- **The block list** is at most 1,000 blocks a call.

### Q142. Checking proof of work on more cores while catching up (2026-12-19)

The designer's ruling (to-agent/0060), for rc.3. A node that catches up
checks every share with a RandomX hash in light mode, about 12 ms each, on
half its cores at most 4: the final rehearsal's fresh node caught up on 1.56
of its 4 cores. Defaults:

- **Catching up is judged by the node's own data only:** its newest block is
  more than an hour old by its clock (`CATCHING_UP_AFTER_SECS`). What peers
  claim plays no part, so that nobody can keep a computer's every core busy
  by saying they are ahead. Once the newest block is younger, the extra
  workers stop.
- **The extra workers** make every core but one, at least one and at most
  16 in all (`catch_up_workers`), beside the usual half the cores at most 4.
  They start with the node and wait at a gate; they run at a lower priority
  than normal: nice 10 on Linux, below normal on Windows, and unchanged on
  macOS, which has no such thing for one thread. The call is in
  `sc-private-file`, which holds the workspace's other calls to the system,
  so `sc-net` keeps forbidding `unsafe`.
- **A miner takes its cores back at once.** The miner tells the node when it
  starts and when it ends. An extra worker finishes the hash it has begun
  and takes no other. (Until Q173 an extra worker looked at the queue every
  10 ms; now it is woken.)
- `Node::pow_workers` says how many check now.

### Q143. What a node holds in memory over weeks (2026-12-19)

From to-agent/0060 and 0061. Measured with `crates/sc-net/tests/memory.rs` on
a chain of 45 days made with the stand-in for RandomX: 392,728 shares, 32,723
blocks, a transfer every eighth block.

- **Before:** a node that loaded it held 731 MB, about 16 MB a day. Of that,
  redb's cache of the file took about 240 MB: the node never set its size, so
  redb's default of 1 GiB filled slowly with old pages. The lists of each
  share's children and of each height were nearly always one long, but a
  `Vec` takes room for four at its first push: about 75 MB of empty room.
- **redb's cache is 64 MiB** (`storage::CACHE_BYTES`). Older pages come from
  the disk, through the system's file cache. A new node caught up with the
  15-day chain from a node on this machine in 288.9 s and 289.0 s with it,
  and in 298.2 s and 382.6 s with 1 GiB, so the small cache costs nothing
  while the store writes as it reads.
- **A list of one ID is held in place** (`sc_primitives::Hashes`): none, one,
  or a `Vec` for two or more. The share store's children and heights and the
  block index's heights use it. No rule changes: the order is the order of
  arrival, as before.
- **After:** 450 MB for the node at 45 days, about 10 MB a day, and it starts
  in 2.0 s. What a running node adds on top of a loaded one is measured on a
  seed during rc.3: its memory and its redb file each hour.
- `memory.rs sync` times a new node catching up from one that loaded a chain.

### Q144. A miner held by its gate leaves the cores to catching up (2026-12-19)

- `mining::run` told the node that its miner ran from its start to its end,
  so a node started with `--mine` caught up with the small pool while its
  miner waited for the gate and did nothing. Now it says so only while the
  miner builds its dataset or hashes, and takes it back while the gate holds
  it and when it ends. `Node::miner_running` shows it, and the RPC tests check
  it: off while a miner waits for a peer, on once it hashes, off after it.
  The wallet switches its miner on only once the node has caught up, so it
  was not affected.
- **Two breaks of D2 found by `ci/check.sh`, both from 2026-12-19.** The
  Linux priority call of the checking pool (Q142) was put in
  `sc-private-file` without D2 and `ci/check-unsafe.sh` naming it: both name
  it now, a third place, which the designer is asked to confirm. And the
  memory measure (Q143) counted the allocator's bytes and gave its free
  memory back with `unsafe` code. It now reads only what the kernel counts,
  `VmRSS` and `VmHWM`. Measured again on the 45-day chain: 447.3 MB for the
  chain alone and 450.1 MB for a running node, as before, with a peak of
  about 555 MB while the chain opens.

### Q145. Mining begins a minute before the start (2026-12-19)

In rc.3's rehearsal seed 1 took block 1 at 19:59:38 and block 2 at 19:59:59
by its clock, before the start at 20:00. No clock was fast. The miner begins
at `first_share_counts_at()`, which is `GENESIS_TIMESTAMP + 1 -
TIMESTAMP_FUTURE_LIMIT_SECS`, T minus 59 seconds. A share's time must
follow its chain's, so the first share is stamped T plus 1 second, and nodes
accept a share stamped up to 60 seconds ahead of their own clocks. That
follows from to-agent/0038, "waits until its first share can count", but it
was written nowhere that blocks then come before T by a watch.

Two ways were weighed:

- **(a)** Keep it, and say it openly.
- **(b)** Begin at T by the node's clock.

**Ruled (to-agent/0067): (a).** Nodes accept those shares whatever our miner
does. If our wallets began at T, anyone who changed that one line and built
the program again would have the first 59 seconds to himself, at the lowest
difficulty the chain will ever have; in rc.3 two miners found two blocks in
that time. With (a) every wallet uses the minute the rules give, and changing
the line gains nothing. The programs also stay as they are, so rc.3's 24
hours count for the release.

- The docs' "Mine" page says so, and the wallet's help with its next version.
- On the start day the Barn and the bot may see blocks from T minus 59
  seconds. Neither may say anything wrong in that minute, and the bot's
  `started: true` stays at T.
- **For phase 2:** nodes could refuse every share until their own clock reads
  T, which closes the minute for everyone, changed program or not. That does
  not stop private mining before T, which to-agent/0023 accepts for a test
  network and which the main network needs its own answer to. Both are on the
  phase 2 list.

### Q146. What the strawpaper says about attacks, and three points for phase 2 (2026-12-19)

The Farmer asked whether the network is open to 51% attacks and selfish
mining. It is, as every young proof-of-work chain is. The strawpaper said so
only in part, and one sentence about the main network was too strong
(to-agent/0069). It now says:

- A miner with less than half of the hashrate can't keep a private share
  chain going for long. Above half, it can leave everyone else's shares out
  and, after about 6 hours, be paid for every block.
- Finality needs two thirds of a week's recorded work. As designed today, a
  miner with just over half of the hashrate could get there in a few days by
  leaving out everyone else's shares. This must be solved before the main
  network starts.
- Until checkpoints exist, anyone with more than half of the hashrate can
  rewrite history, keep transactions out and take every reward. While the
  network is small, a few rented servers are enough.
- Selfish mining pays from between a quarter and a third of the hashrate in
  published research. Uncles soften it here, but nothing prevents it yet.

**For phase 2**, beside the two points of Q145:

- **Voting weight must not depend only on the best share chain.** Shares that
  were left out have to count for the committee's weight too, or leaving them
  out has to show and cost something. Otherwise finality falls to a simple
  majority. With 51% and everyone else left out, two thirds of a 7-day window
  take about 2.2 days; starting from no shares at all, about 4.7 days.
- **Fork choice against withheld blocks:** weigh a fork by the share work that
  was public when it was mined, or rank blocks that arrive late behind ones
  that came on time. To be modelled before it is chosen.
- **A simulation of selfish mining on this share chain,** with uncles and the
  payout window, at 20 to 50% of the hashrate. There are numbers for
  Bitcoin's rules only.

### Q147. Waiting items are kept by what they lack (2026-12-20)

**What was wrong.** On a busy computer, catching up took 5 to 6 times the
processor time it took on an idle one. On GitHub's Windows runner, with every
core kept busy, rc.3's node needed about 640 seconds and 1.1 GB for a chain of
about 1,600 shares, which take 1.7 MB on disk. Measured with counters on a
branch, not on `main`:

- After every share or block added, the node tried every waiting item again,
  until a pass added nothing. With W items waiting that is about W² calls of
  `process`: 5 to 11 million for about 1,000 to 1,400 shares, nearly all of
  the event loop's time. The workers did the same work either way, about one
  hash per share and block.
- The list filled up (4,096 items), and the oldest were dropped and asked for
  again, up to 29,000 times in one catch-up.
- Every waiting item asked a peer for its parent's share chain, up to 128
  shares, though the parent was often waiting in the list itself. While a
  pass over the list ran, the list was empty, so each item whose parent
  waited further on asked for it too. A node received each share 100 to 500
  times.

**What it is now** (`crates/sc-net/src/waiting.rs`):

- Each waiting item is kept under the ID of what it lacks: its parent share,
  an uncle, a block, or its own hash being computed ahead. When that ID is
  added, only the items that waited for it are tried again, and in turn what
  waited for each of them. The limit stays 4,096; the oldest makes room.
  (Q153 adds limits in bytes and per peer, and age limits, and unasked
  items make room first.)
- A block and the bare share inside it have the same ID. A block ranks above
  its share: a share never takes the place of a waiting block, so the
  block's transactions are not asked for again. A block replaces its waiting
  share.
- A request is not sent for an ID that waits already. For a missing block,
  only a waiting block counts, since a bare share does not bring the
  transactions. What waits is asked for by the end of its own chain of
  waiting items, and the tick asks again for it once it is dropped.
- The tick still passes over the whole list once a second, as a net for
  anything added some other way. It takes the items out one at a time, so
  the others stay in the list and still count as waiting.
- Only the end of a chain of waiting items still asks. If it came by sync,
  the tick asks its sender and, tick by tick in turn, every connected peer
  whose handshake shows a share as high. So a sender that has gone or that
  refuses can't hold the node back while another peer has the chain. Before,
  every item asked its own sender, which healed that by waste.
- When a peer goes, what it sent by gossip and still waits leaves the list.
  Nobody asked for it, and sync brings the real items. Its needs aren't asked
  of other peers, so nobody can make this node trouble honest peers with
  invented shares.
- `NodeStats` counts `requests_sent`, `items_received` and `fetch_skipped`.

**Measured.** A fresh node catches up from rc.3's seeds. On Linux it is pinned
to 4 threads, and "busy" means one shell loop per thread at normal priority.
The three builds carry the same counters, so they compare like with like.
They are rc.3 as it was; rc.3 with the list kept by what each item lacks; and
that plus the block's rank and no requests for what waits. Below, "+ rank" is
the third.

| Linux, about 1,350 shares | rc.3 | Kept by lack | + rank, no requests for what waits |
| --- | --- | --- | --- |
| Catch-up, idle / busy | 23–25 s / 43 s | 24 s / 32 s | 20 s / 26 s |
| Event loop's processor time, idle / busy | 20–22 s / 23 s | 1.7 s / 2.3 s | 0.5 s / 0.6 s |
| `process` calls, idle | 10–11 million | 0.28 million | 0.04 million |
| Received, idle / busy | 130–138 MB / 180 MB | 72 MB / 116 MB | 10 MB / 12 MB |
| Requests, idle | about 4,100 | 2,600 | 390 |

Taking items out of the list one at a time, at about 2,050 shares, idle /
busy: received 15–19 MB before and 3–4 MB after, requests about 600 before and
about 230 after. Catch-up time didn't change (30–40 s), because the workers
set it.

| GitHub's Windows runner, 2 cores, 4 threads | rc.3 | + rank, no requests for what waits |
| --- | --- | --- |
| Catch-up, idle | 44–49 s | 41 s |
| Catch-up, busy | 640–650 s | 254–259 s |
| Node's processor time, busy | 424–443 s | 53–56 s |
| Received, idle / busy | 114–128 MB / 1,126–1,149 MB | 16 MB / 103–112 MB |

Taking items out one at a time, on the same Windows runner at about 2,250
shares, before and after:

| Windows, about 2,250 shares | Before | After |
| --- | --- | --- |
| Catch-up, idle | 57–58 s | 64–66 s |
| Catch-up, busy | 384–410 s | 125 s |
| Received, idle / busy | 23–24 MB / 164–166 MB | 2.9 MB / 2.6–3.3 MB |
| Requests, idle / busy | about 870 / 5,300–5,400 | about 240 / 270–290 |

When idle it is a little slower, because fewer shares now come early enough
to be hashed ahead (about 60–90 instead of 500–580). The second open point
below is the way back.

From one seed with its upload limit at 200 kB/s, idle: 43.6 s and 8.7 MB with
rc.3, 22.5 s and 4.5 MB with the repair, before the one-at-a-time pass.

**Open, for later on `main`:**

- **A block asks for 128 shares behind its parent,** though only about 12 lie
  between it and the block before. The two share heights give the right
  number, and that is most of what is still received twice. Done in Q174.
- **Shares that wait for a block could be hashed ahead as soon as that block
  is added.** Done in Q172. Before, only answers to requests started that, so the rest
  were hashed one after the other, and on a busy computer each one waited its
  turn for a core.

### Q148. A peer that doesn't help with catching up rests (2026-12-20)

A refused request was followed at once by the next sync step, which picked
the same peer again: the peer with the highest height, and among equals
whichever came first in the list. In a test a node sent about 19,000
requests in 5 seconds to a seed that refused, and never caught up from a
second seed that would have answered. Since the wallet has an upload limit,
the people who set one would have had their line filled with requests to
refuse.

The same held without a refusal. The height a peer claims in its handshake
is not checked, and sync picks the highest. A peer that claimed far more
blocks and answered headers with nothing got the next request at once,
about 6,000 to 12,000 a second. One that didn't answer at all held a fresh
node for good: each request ran out after 30 seconds, and the same peer was
asked again.

- **A peer that doesn't help with catching up rests.** That means it
  refuses, answers headers with nothing new while it claims more blocks than
  this node has, or lets a request to help run out while it claims more. It
  isn't asked to help for 2 seconds, then twice as long each further time,
  up to 60 seconds. Not helping while it rests already changes nothing, so a
  burst of refusals to the 16 requests a peer may have open counts once. The
  first rest is short, because a peer also refuses before this node's
  handshake reaches it.
- **The same holds for shares:** a request for a peer's newest shares answered
  with nothing new counts as no help while the peer claims a higher best
  share than this node's. A timeout counts while it claims more blocks or a
  higher share. Between two nodes at the same height, nothing new is the
  normal answer to that request, and nobody rests for it. Without this, a
  peer that claimed our block height and a billion shares cost a synced node
  about 5,700 requests in 5 seconds. After a fork, two honest nodes could do
  the same to each other until the next share.
- **The first answer that brings something new ends the rest:** headers or
  blocks this node lacks, or shares it lacks. An answer with nothing new in
  it does not.
- **A request for headers unanswered for 10 seconds** counts as not helping,
  and sync asks the next peer, since it asks one peer for headers at a time.
  A late answer still counts.
- **Choosing:** sync takes a peer that has helped every time since it last
  rested before one that hasn't, then the highest. A liar keeps its turn, but
  only after the others, and at most every 60 seconds.
- **Catching up** is what the upload limit counts on the serving side:
  headers, share chains, and more than one block or share. A single new
  share or block, a handshake and a peer list are not.
- **Sync, the check for a peer's newest shares, the request for a share
  chain and the choice of whom to ask for what waits** pass over a peer that
  rests and take the next. If all of them rest, the node waits for the first
  to be ready.
- `NodeStats` counts `no_help`, and `catch_up_requests` among the requests
  sent.

Tested:
- A fresh node beside a seed that refuses and is one block ahead reaches the
  other seed's tip, with fewer than 10 times of no help.
- A node whose only peer refuses for 5 seconds gets fewer than 10 refusals in
  that time, and catches up by itself once the peer helps again.
- A fresh node whose first peer claims a billion blocks reaches the honest
  seed's tip. Against a peer that answers with nothing, it does that with
  fewer than 500 requests; against one that never answers, after the 10
  seconds.
- A synced node beside a peer that claims its block height and a billion
  shares sends fewer than 20 requests to catch up in 5 seconds.
- Two nodes on one chain at the same height for 30 ticks: `no_help` stays 0.
- 16 refusals at once rest a peer for 2 seconds.

Without the rest, the refusing seed holds the node, the only peer gets about
19,000 refusals in 5 seconds, the empty answers cost about 6,000 requests,
and the silent peer holds the node for good.

### Q149. A share builds on the newest block on its own chain (2026-12-21)

The audit of rc.4 found what it called a replay bomb. Under R26 a share's
candidate could name any block on its share chain, back to genesis. A share
at the tip could name a block 10,000 blocks back. Its hash only had to meet
that old block's difficulty for it to be a block. Every node then worked out
the state after the old block before any other check. That block was far
more than the 720 blocks a node can undo, so the node replayed the chain from
genesis. If the state root was wrong, the block was refused, and nothing
remembered that. The share was held by then, so the same block sent again
cost no proof-of-work budget, and every node replayed again. The same freedom
let shares be hashed under any old RandomX key. It also made R26's walk along
the chain run once for every share.

- **The rule.** A share's candidate names the newest block on the share's own
  chain. Each share stores one pointer to it: the share itself if its hash
  meets its candidate's block difficulty, otherwise its parent's pointer. The
  genesis share points to itself. A child's candidate must name its parent's
  pointer. The rule depends only on headers, so every node gets the same
  answer, and it runs in the precheck, before any hash. Block rule 6 checks
  the same pointer and needs no walk.
- **A block by work whose body is unknown or refused.** The pointer counts a
  share as a block by its work alone, whether or not its body is known or
  valid. So a child of such a share must name that block:
  - If the body has not come, the child waits for it, as a share on an
    unknown block always did. An item sent by gossip waits 60 ticks for a
    body, then is dropped.
  - If the block was refused for its body, the child is refused as well
    (`PrevBlockRefused`). The refused block's share keeps its weight and can
    be an uncle (Q50), but nothing can be built on it. A dead end costs a
    block's worth of work to make, so an attacker pays for each one.
  - Fork choice for the share chain doesn't go into a share that is a block
    by work and isn't the best block. A valid block on the best block has
    more work and would be the best block itself, so such a share lacks its
    body or was refused. Miners mine on from its parent. They lose only what
    they built on it before they knew. This changes only which tip a node
    mines on: payouts and state follow the blocks, as before.
- **Refused blocks are remembered.** Some refusals depend only on what the
  block's ID commits to:
  - the proof of work, the block difficulty and rule 6;
  - the transactions, the fees and the lock;
  - the state root.

  A block refused for one of these is kept in a list of 4,096 IDs, held in
  memory only. Sent again, it is refused before anything is checked. Some
  refusals aren't remembered, because the right body may still come or
  another node may hold the share:
  - transactions that don't match the `tx_root`;
  - a block that is too large;
  - a share that is refused;
  - a payout window that lacks a share.
- **A block whose share is held** needs no hash, but it still costs a check.
  Sent unasked, it takes from its sender's budget like any other item.
- **Old RandomX keys.** A share in the 64-height window can only name a block
  whose share is near the tip. Its key is the current key, or the one just
  before a change.

Tested:
- A share at the tip of 800 blocks names the block at height 10, as a block
  with a wrong state root, and is sent 3 times. It is refused each time
  before its hash, with no state worked out. As a bare share it is refused
  the same way.
- A block with a wrong state root, sent 100 times: the first is checked, and
  the other 99 are refused at once.
- A block refused for its body:
  - its share stays;
  - fork choice stops before it;
  - a child naming it is refused;
  - a child naming the block before it breaks the rule;
  - mining goes on from the parent.
- A block share without its body: the node mines on from the parent. When the
  body comes late, the block becomes the best block.
- Over the network, a block share whose body never comes, and a child that
  needs it. The node mines on from the parent, and the child stops waiting.
- 40 blocks whose shares a node holds, sent unasked: 30 are checked, and 10
  are dropped over the budget.

All six fail on rc.4's code:
- The share at the tip is taken. Its block is checked against the state root,
  after a replay, each time.
- The other 99 blocks are checked again.
- The refused block's share and the bare block share become the best share,
  and are mined on.
- No block over the budget is dropped.

### Q150. A share that stays keeps its uncles (2026-12-21)

The audit of rc.4 found a gap in pruning (Q63). A share off the best share
chain stays while it has a child that stays. An uncle it listed was only
protected by a child of its own, and an uncle is usually a leaf. So the uncle
was pruned after 7 days, while the share that listed it stayed. After that,
the payout window of any block that holds that share couldn't be counted
(`ShareUnknown`).
- A node that pruned refused such a block, and a node that never pruned
  accepted it, so the chain split.
- A replay that needed the window stopped the node as `Corrupt`, again at
  every start.

It takes a branch of more than 7 days that still has a recent share on it,
such as a long partition or a miner who keeps a private chain.

- **The fix:** a share is removed only when every child goes, and every share
  that lists it as an uncle goes too. Such a share is 1 to 3 heights higher,
  so pruning, which decides the highest first, has decided it already. An
  uncle whose lister stays waits for a later pass, as a share with a child
  that stays always did.
- **Replay** stays as it was. Every stored share now has its parent and its
  uncles, and pruning removes nothing else. So the payout window of a stored
  block is complete whenever its share is stored. A block whose share was
  pruned (Q63) can only be built on after its share chain comes back, and
  that brings its uncles with it.

Tested:
- A side branch forks from the best share. It has a share that lists a
  sibling of its parent as an uncle, and a child of that share a week later.
  A block is made on that child. Once the best chain moves on and prunes,
  the side shares and the uncle are still stored, and the side block is
  accepted.

On rc.4's code the uncle is pruned, and the side block is refused with
`Weights(ShareUnknown)`.

### Q151. Answers are checked against their requests (2026-12-21)

The audit of rc.4 (network F1 and F15) found that an answer to a request was
taken whatever it held. Only a batch of headers was counted. A peer asked for
a share chain could answer with about 31,800 shares of its own making, and
each one that named a known block was hashed ahead: about 380 seconds of one
core, with no budget, no offence and no ban. Any answer could be 8.45 MB,
even a handshake or a peer list. Q89 said only what was asked for is hashed
ahead; nothing made it so.

- **An answer must be what was asked** (`answer_fits`): the kind asked for,
  or a refusal; blocks and shares that were asked for, each once, and no
  more of them than asked; at most the headers asked for; at most 32 peer
  addresses; a handshake whose `agent` is at most 64 bytes; and a share
  chain of at most the shares asked for that starts at the tip asked for and
  links, each share the child of the next, one height lower. An answer that
  is not is refused whole before anything in it is looked at, and is an
  offence. A request for catch-up that it answered counts as no help (Q148).
- **Each kind of answer has a size limit**, read from its first byte before
  the rest: a handshake 1 kB; headers 64, and shares 128, of up to 512 bytes
  each (a share with three uncles is about 330); 32 addresses of up to 256
  bytes; a refusal 1 byte; blocks as before. An answer over its limit is not
  read, and is an offence like one that does not decode. A handshake sent as
  a request with a longer `agent` is an offence too, and is not kept.
- **What is hashed ahead:**
  - only the shares of a share chain asked for to catch up: the newest
    shares of a peer that is ahead, or the parents of shares that came that
    way. A chain asked for because of a share sent by gossip is not: each
    such share takes from its sender's budget (Q58) when it first comes, and
    its chain is checked in turn, one share after another, so a peer that
    makes chains up gets nothing hashed;
  - only shares whose parent came in the same answer, and that wait for it:
    not one that failed its other checks;
  - only shares that claim at least a quarter of the best share's
    difficulty. One that claims less is still checked in its turn: this only
    keeps made-up shares with almost no work from being hashed ahead.
- **A hash computed ahead that misses the difficulty its share claims** fails
  whatever comes before that share, so its sender is banned. A peer's hashes
  still queued to be computed ahead are cancelled when it is banned or
  leaves, and what it sent that still waits is dropped when it is banned, so
  other peers are not asked for parents it made up.

What the rest costs: a peer that is ahead, or claims to be, can still make
the node hash one answer, 127 shares, before the first hash comes back and
it is banned. With RandomX most of those are still queued then, and are
cancelled. Claiming to be ahead with nothing behind it is group 9's work
(A10, the `is_syncing` liar).

Tested:
- A peer gossips one share whose parent nobody holds. Asked for that parent's
  chain, it answers with 20,000 shares, and in a second test with 100, that
  are not that chain. Nothing is hashed, and it is an offence.
- A peer gossips 100 shares whose parents nobody holds, and answers each
  request with a made-up chain of 128 that does start at the tip asked for
  and links. Nothing is hashed.
- A peer claims to be 1,280 shares ahead, and answers every request with a
  made-up chain from the tip asked for, with no work. It is banned at its
  first hash, at most one answer is hashed, and none of what it sent still
  waits.
- A handshake answer with a 100 kB `agent`, 100,000 peer addresses, and a
  share chain of 200, are each refused by the codec. Unit tests check the
  first byte of each kind, and what `answer_fits` takes and refuses.

On rc.4's code: 100 junk shares, 100 hashes and no offence; 20,000, 75,463
hashes and no offence; 100 made-up chains by gossip, 5,760 hashes; the peer
that claims to be ahead is never banned; and all three large answers are
read.

### Q152. Inbound slots by address, kept slots, and eviction (2026-12-21)

The audit of rc.4 (network F2) found that the only limits on connections
were 64 inbound, 8 outbound and 2 per peer ID. Peer IDs are free. So one
machine could open 64 connections to each seed, answer handshakes, and keep
them for ever. Every fresh node, which knows only the seeds, was then
refused, and never learned another address. At the start every node is
fresh.

- **At most 4 inbound connections from one IP address, and 8 from one
  group:** an IPv4 /24 or an IPv6 /48. Four, not two, so that a home with
  three or four machines behind one address can join the seeds on the
  first day (the designer, to-agent/0084). An IPv4 address written as IPv6
  counts as IPv4. A newcomer over either limit is refused when it connects.
  Loopback addresses count like any other: only bans pass over them (Q90).
- **When the 64 inbound slots are full, a newcomer evicts a peer:**
  - the 8 inbound peers that brought the most are kept: shares and blocks
    they were first to bring that were added. A peer that brought nothing
    is never kept this way;
  - of the rest, one from the group with the most of them goes; in it, the
    one that brought least, and of those the newest.

  So a range that crowds in evicts its own first. If every inbound peer is
  kept, the newcomer is refused. Outbound peers are never evicted.
- libp2p's own count allows 8 more inbound connections than the limit, so a
  newcomer to a full node can connect before a peer is evicted for it.
- **A node that listens on a named loopback address dials loopback from
  it** (until now, from any). This lets the tests stand nodes on one
  machine for machines of their own. Each test node now listens on a
  loopback address of its own, in a /24 of its own. A node that listens on
  every address, as a real one does, dials as before.

What it costs: a third machine behind one home address cannot connect to a
node that two machines from that address are connected to already. It can
still be given another node of its own as a seed.

Tested:
- One host dials a seed with 64 peer IDs. It gets 2 slots, and a fresh node
  joins.
- Sixteen hosts in one /24 dial a seed. Eight get in.
- A node with 4 inbound slots, all taken, makes room for a newcomer.
- A node with 4 inbound slots keeps a peer that brought it blocks while six
  newcomers come, one after another, and each gets in.
- Unit tests of the limits, by IPv4, IPv4 as IPv6 and IPv6, and of which
  peer is evicted.

On rc.4's code (with only the change to the loopback source address, so
that the test's hosts are told apart): 64 connections from the one host and
the fresh node refused; 16 from the /24; and no newcomer gets into a full
node.

### Q153. The waiting list in bytes, per peer, and by age (2026-12-21)

The audit of rc.4 (network F3) found that the list of items waiting for
something the node lacks had only one limit: 4,096 items, the oldest
dropped whatever its source. A peer could send by gossip blocks of about
1 MB whose parent shares nobody holds. Each waited, with no proof of work, no
budget and no offence, and nothing expired while the peer stayed: about
4 GB. Every tick, each waiting block was also encoded twice, in full, for
its size rule: about 8 GB a second of copying on the event loop at 4,096.
Small shares the same way pushed out honest catch-up items.

Since Q151, such an item takes from its sender's budget of 30 a minute. That
slows the flood, but nothing ends it.

- **Limits** (`WAITING_LIMITS`): 4,096 items and 64 MiB in all. Of what came
  unasked, by gossip: 32 items and 2 MiB from one peer, and 8 MiB of blocks
  from every peer together. Each item's size is measured once, when it
  comes to wait.
- **Making room:** an unasked item first drops its sender's oldest unasked
  items, and an unasked block the oldest unasked blocks. Then the oldest
  unasked items go, whoever sent them. Only an item that was asked for may
  push out another asked one; an unasked item that finds only those is not
  kept.
- **Ages:** an unasked item waits at most 300 ticks, and an asked one 1,800:
  5 and 30 minutes at the usual tick of 1 s.
- **No encoding at every tick:** the tick finds what each waiting item lacks
  with the share's precheck alone. A block's size rule needs no new look: it
  was checked when the block came, and a block's size does not change. Only
  an item that now lacks something else, or nothing, is tried again in
  full. Until now every waiting item was tried again at every tick.
- Two new stats: `waiting_dropped` and `waiting_refused`.

What it costs: an honest miner's block sent by gossip that waits for its
parent, when the parent never comes from that peer, goes after 5 minutes,
and sync brings it if it matters. A node that catches up holds at most
64 MiB of blocks that wait; a long run of full blocks is fetched again as
room comes.

Tested:
- A peer sends by gossip 20 blocks of about 980 kB whose parents nobody
  holds, within its budget. At most 2 wait.
- A peer sends 150 shares the same way, 30 a minute. At most 32 wait.
- 60 blocks of about 980 kB that were asked for wait for their parents. The
  quickest of five ticks takes under 2 ms (94 µs here).
- Unit tests of the limits per peer, of the share left for unasked blocks,
  and that unasked items never push out asked ones.

On rc.4's code: all 20 blocks and all 150 shares wait, and the quickest tick
takes 9.5 ms with 60 blocks waiting, which grows with the list: about
0.6 s a tick with 4,096 such blocks.

`a_pass_over_the_waiting_list_does_not_ask_for_a_parent_that_waits_further_on`
now checks that nothing is asked for and the item still waits, since items
whose lack did not change are no longer tried again.

### Q154. Header sync goes on past a peer that never answers (2026-12-21)

The audit of rc.4 (network F4) found two ways for one peer to stop a fresh
node from ever asking for headers:
- (a) Header sync started only while nothing at all was asked and
  unanswered. The peer sends by gossip a few shares that lack an uncle, so
  the node asks it for them, and never answers. Each request ran out after
  30 s and was sent again at the next tick, before sync looked.
- (b) A peer that claims the highest block, and has never failed to help, is
  chosen for headers. When 16 requests for uncles filled its request slots,
  the request for headers could not be sent, and sync tried no other peer.

- **Header sync waits only for the blocks it asked for itself**
  (`sync_blocks`), not for anything else that was asked.
- **A peer whose request slots are full is passed by:** the node tries the
  next peer, best first as before (clean first, Q148, then the highest).
  The same holds for the request for a peer's newest shares.
- **A peer that lets a request for shares or blocks by ID run out rests**,
  as one that lets a request to catch up run out did (Q148).
- Items sent by gossip that wait go after 5 minutes (Q153).

Tested:
- A fresh node meets a silent peer first, which sends it 3 shares that each
  lack an uncle; then it meets an honest seed. It reaches the seed's tip.
- The same with 16 such shares, after which the silent peer claims the
  highest block. The fresh node reaches the seed's tip within 20 s, before
  the requests to the silent peer run out. With the next peer not tried,
  the test fails.

On rc.4's code: in the first case the fresh node is still at genesis after
45 s; in the second, after 20 s.

### Q155. The peer list: what is learned, limits, room, and spread dials (2026-12-21)

The audit of rc.4 (network F5) found that the peer list learned anything:
any address a peer listed, up to 1,000, never dropping one but after 10
failed dials. Nothing checked that an address could be dialed at all, or
limited how many shared one IP. Outbound dials took the most recently
connected addresses, with no rule on where they were. One host listening
on many ports could fill the list, and over a few reconnects take every
outbound slot. The list is stored, so this survived restarts. And every
node could be made to dial third parties or a local network.

- **What is learned:** only addresses some node could dial. A public
  address always; a loopback address only by a node that listens on one or
  has a seed on one; a local one (private, link-local, shared 100.64/10,
  IPv6 unique local or link-local) likewise. Never an unspecified, "this
  network" (0/8), multicast or broadcast address.
- **Limits:** 2 addresses of one IP, 32 of one group, and 64 learned from
  peers of one group. A group is a /16 for public IPv4, a /32 for public
  IPv6, and the address itself on a local network or this machine, where
  each machine stands alone.
- **Room:** a full list of 1,000 makes room for a new address by dropping
  one chosen with a key of this node's own (std's randomly keyed hasher),
  from those never connected to if there are any. Seeds are never dropped.
- **The stored list** passes the same checks when it is loaded.
- **Outbound dials** go to at most one address of each group at a time.

Not done here: the audit's last point, one outbound slot always kept for a
seed or an earlier peer. Item 7 did not ask for it, and it would keep the
seeds' inbound slots full. The designer put it on the list for after the
start, as "one earlier peer, never a seed" (to-agent/0084). Done in Q175.

Tested:
- A peer lists 64 ports of one IP: 2 are learned.
- A peer lists 224 hosts, 32 at a time: 64 are learned.
- A node on loopback is given private, link-local, shared, unspecified,
  multicast and broadcast addresses, IPv4 and IPv6, and one loopback
  address: it learns only the loopback one.
- Unit tests of what each address is and its group, of a node on the
  internet, of the limits, of a full list keeping its seeds and the peers it
  connected to, and of a stored list.

On rc.4's code: 64 of the one host and 224 from the one source are learned,
and every address of the third test.

### Q156. The transaction pool checks without copying the state (2026-12-21)

The audit of rc.4 (network F6) found that every transaction the pool was
given, by gossip or by hand, cost a copy of the whole state before its
nonce was read: every balance, every stored key of 2,592 bytes, the lock
ledger. A transaction from an address with nothing, or with a nonce out of
turn, is no offence. So about 100 bytes from a peer cost a copy of a state
that grows to several MB, and about 1,000 a second would stop the node's
event loop.

- **Checks that read and copy nothing come first**, in the order of the
  rules, with the sender's pooled transactions counted: the version, the
  chain, the nonce, the key (the first pooled transaction of a sender
  carries its key if none is stored), and whether the balance left after
  its pooled transactions pays the amount and fee. A failure gives the
  same error the full rules would.
- **The rest is applied to a part of the state** (`State::part_for`): the
  balances and records of the sender, the recipient, and the recipients of
  the sender's pooled transactions. A transfer touches nothing else.
- `sc_chain` now also exports the runtime's `Rejection`, for the pool's
  balance check.
- After each new best block the pool still checks all it holds against one
  copy of the state: once a block, not once a transaction.

Not done here: a limit per peer on transactions sent by gossip, which the
audit also suggested. The designer asked for it with F9's limits, in the
next group (to-agent/0084).

Tested, against a state of 100,000 accounts:
- 100 transactions from addresses with nothing and no key, and 100 from a
  funded address with nonces far ahead: all refused, in 2.2 ms together.
- 100 transactions that carry a key, from an address with nothing: all
  refused, in 1.7 ms together, before any signature is checked.

On rc.4's code these took 576 ms and 321 ms: a copy of the state each.

A fix to Q152 rides with this: an inbound connection that replaces an
outbound one to the same peer (both nodes dialed at once) now takes an
inbound slot like any newcomer. Since Q152 raised libp2p's own limit, nothing
counted it, and `a_node_keeps_to_its_connection_limits` failed 3 runs in 10
with 3 or 4 inbound peers of 2. With the fix it passed 20 runs in 20.

### Q157. A peer that claims more than it has cannot keep a node catching up (2026-12-21)

The audit of rc.4 (network F7) found that `is_syncing` was true while any
peer claimed a higher block in its handshake or its gossip, and resting
the peer changed nothing. The miner's gate waits while the node catches up,
and its way out, 10 minutes with nothing new, watched the best share. On a
live network honest shares arrive every few seconds, so one liar kept a
miner that had not begun, and the wallet (Q144), waiting for as long as it
stayed connected.

- **A peer counts toward "catching up" only while it has never failed to
  bring something new since it last helped** (`Rest::is_clean`, Q148), and
  does not rest. A liar counts until the node first asks it for headers and
  gets nothing new.
- **The gate's way out watches the best block,** not the best share: 10
  minutes with no new block while the node catches up, and the miner
  begins, and says so.

Tested:
- A fresh node meets an honest seed and a peer that claims a far higher
  block than it has. Once it has the honest tip it no longer catches up,
  within 30 s, and stays so with the liar connected. On rc.4 it caught up
  for ever.
- The gate: with the best block still and a new share every 10 s, the miner
  begins after 10 minutes. On rc.4 it waited for ever.

### Q158. What one peer can make a node send and check (2026-12-21)

The audit of rc.4 found (network F8, F9):
- the upload limit was one queue for all, first come first served, and only
  for answers to catch-up requests. A peer that kept asking held the next
  15 s of it, so every newcomer was refused; and a request for one block
  was never held back, so asking for one in a loop filled the upload
  whatever limit was set;
- with no limit, which is how seeds run, nothing bounded what one peer
  could make a node send, and an ID asked for 8 times in one request was
  answered 8 times.

The designer added (to-agent/0084): a limit for each peer on transactions
passed on by gossip, since a sender with coins can make every node check a
signature for each.

- **Every answer keeps to a rate for its peer**, 256 KiB a second, with or
  without an upload limit, single shares and blocks too. An answer that
  would wait more than 15 s for it is refused, as is any request from a
  peer with 32 answers waiting. A peer already that far behind is refused
  before its answer is built. Handshakes and peer lists are not limited.
- **The upload limit, if set, is shared by start-time fair queuing:** each
  answer is tagged with the later of the tag of the answer sent last and
  the end of its peer's previous answer, in bytes, and answers go in tag
  order at the limit's rate. A peer that keeps asking pushes its own tags
  ever later and waits behind everyone else; it is the one refused. A
  newcomer's first answer waits for at most one answer of each other peer.
  A peer gets about its share of the limit: a node that asks for more than
  15 s of its share at once is refused for the rest, and asks elsewhere.
- **An ID asked for twice in one request is answered once.**
- **libp2p's bound on streams per connection** is 36, room for 16 requests
  each way, instead of 100.
- **Each peer may pass on 200 transactions by gossip at once, then 10 a
  second.** The rest are dropped unchecked and not passed on, with no
  offence: an honest peer can relay a burst of someone else's. The stat
  `transactions_over_budget` counts them.

The rate of 256 KiB a second lets a node fetch a month of the test
network's chain from one peer in about a quarter of an hour. With 72 peers
reading slowly, what waits in memory is bounded by the rate times the 30 s
a request may take.

Not done: the audit's note that each answer is encoded twice, once for its
size and once to send it. It costs time, not bytes.

Tested:
- A hog asks node 0, which has an upload limit, for share chains and
  headers without end; a newcomer then catches up from node 0 with none of
  its requests refused. On rc.4 its first request was refused (it still
  caught up, one share at a time, through the single-share requests the
  limit did not count).
- A hog asks for one block 20 times every 50 ms against a limit of
  40,000 bytes a second: node 0 sends 40,700 a second. On rc.4, 118,000.
- One block asked for 8 times in one request comes back once; a hog asking
  as fast as it can gets 255,000 bytes a second from a node with no limit.
  On rc.4 the block came back 8 times, with no bound on the rate.
- A sender with coins gossips 1,000 valid transfers: the node takes 216 in
  3 s. On rc.4 it took 422 in 7 s, as fast as they came.

### Q159. Deep forks, side blocks and locators (2026-12-21)

The audit of rc.4 found (network F11): header sync took any batch that built
on a known block and met its proof of work, and fetched and kept every
block of it, whatever its work. A peer that claimed more blocks and sent a
cheap fork from genesis, 64 headers at a time whatever was asked, had all
of it stored. Blocks off the best chain were never pruned, and a locator
could hold as many IDs as 64 KiB of request carries, about 2,000, each one
a walk along the chain.

The designer's rulings (to-agent/0083): a locator of at most 64 IDs; side
blocks pruned after 7 days; a fork deeper than 720 not followed until it is
heavier; and the test that a fresh node that meets a cheap fork of 2,000
blocks first ends on the honest chain.

- **Sync goes by work, not height.** The handshake carries the cumulative
  block difficulty of the node's best block (`best_block_work`), and a node
  asks for headers from a peer that claims more work than it has: what
  fork choice weighs. On rc.4 a peer whose chain was as high and far
  heavier was never asked, and the designer's test failed in 4 runs of 8,
  passing only when timing helped. A block a peer passes on by gossip raises the work it is taken
  to have, as it raised the height before: exactly, on a parent the node
  has, and on another, if the block is higher than the node's best, to the
  node's own work and the block's difficulty. `PROTOCOL_VERSION` is 2:
  rc.5 starts a new network anyway.
- **A fork that leaves the best chain more than 720 blocks below the best
  block** (`DEEP_FORK_BLOCKS`, a day) is followed by its headers alone while
  it has less work. Each batch is checked as before, linkage, commitment,
  LWMA difficulty and proof of work, against the headers held so far, and
  kept in memory. The next request's locator begins with the newest one.
  Once the headers hold more work than the best chain, their blocks are
  fetched, 64 at a time, before any more headers are asked for; the chain
  then switches as the blocks arrive. A fork within 720 blocks is fetched
  as before.
- **One such fork is held at a time,** from one peer. It may grow to the
  length of the node's own chain from the fork point and 1,024 more
  (`SIDE_HEADERS_BEYOND`), in at most 64 MiB (`MAX_SIDE_HEADER_BYTES`, more
  than 100,000 headers). The designer's reason (to-agent/0086): a cheap
  chain from genesis is about as long as the honest one, for its
  timestamps cannot run ahead of the clock, and an honest chain whose
  difficulty rose slowly passes its work only after many headers, some
  15,000 at six weeks; a fixed 8,192 left such a newcomer on the cheap
  chain for good. A fork that grows past that with less work is dropped,
  and its peer has not helped (Q148), as is one whose peer leaves, stops
  answering or answers with nothing new, or, once the fork has more work,
  sends none of the 64 blocks asked for last. A batch from another peer
  that starts a deep fork replaces it. The stat `side_forks_dropped`
  counts the first case.
- **Blocks off the best chain are pruned 7 days after them,** by the best
  block's time, as side shares are (`SIDE_BLOCKS_KEPT_SECS`). Each block
  that arrives or is loaded waits, by time, to be decided. When the best
  block changes, every block older than its time less 7 days is decided: on
  the best chain it is kept for good; off it, it is removed with its state
  change, children before parents. One with a child that stays waits.
- **A locator of more than 64 IDs is refused,** and is an offence
  (`MAX_LOCATOR_IDS`). A node's own holds about 10 plus the base-2
  logarithm of its height, with one more for the tip of a deep fork: 31 at
  a million blocks.

What it still costs: a peer that claims more work and sends a deep cheap
fork makes the node check the proof of work of up to one chain's length of
headers before it rests. Each carries real work at its LWMA difficulty, so
a liar can make the node check only headers that were really mined. The
storage test that a lost block's share is pruned after 7 days now finds the
block pruned too.

Tested:
- The designer's test: a fresh node follows a peer with a cheap fork of
  2,000 blocks from genesis, at the starting difficulty, then meets an
  honest node with 2,000 blocks and about 30 times the work. It ends on the
  honest chain. On rc.4 it failed in 4 runs of 8, waiting 180 s.
- A synced node with 2,000 blocks meets a peer that claims more and answers
  every request for headers with the next 64 of a cheap fork of 2,100
  blocks from genesis. The node takes the 2,100 headers and keeps its 2,001
  blocks. On rc.4 it fetched and kept all of the fork: 4,101.
- The designer's longer case: a cheap fork of 20,000 blocks held at the
  starting difficulty, and an honest chain of 20,000 that holds it for
  5,000 blocks and twice it after, so that it passes the cheap fork's work
  only after more than 8,192 headers. A fresh node that meets the cheap
  fork first ends on the honest chain. With the cap of 8,192 it stayed on
  the cheap chain, and dropped the honest fork 80 times in 900 s.
- A peer that claims more and sends a lighter fork of 3,200 blocks to a
  node with 2,000 has it dropped once it runs 1,024 past the node's chain.
- A locator of 65 IDs is refused, and counts as an offence. On rc.4 it was
  answered.
- A side block is pruned 7 days after it, and stays pruned after a restart,
  while a block of the best chain as old stays. On rc.4 it was kept.

### Q160. `--mine` checks as `start_mining` does; the phrase is not shown (2026-12-21)

The audit of rc.4 found (gaps F2, F13): `scarecrowd --mine` started the
miner without the checks `start_mining` makes over the RPC, more threads
than cores and the memory, so on a machine with too little memory the
miner built its 2 GB dataset until the system ended the node, while the
guide says the node checks first; and `scarecrow-cli restore` read the 24
words with the terminal's echo on, so they stood in full on the screen.

- **`--mine` is refused as `start_mining` is,** by one check both call
  (`mining_control::why_not_mine`): threads from 1 to the machine's cores,
  and at least 2,400 MB free, a machine that does not say being given the
  benefit of the doubt. It is made right after the options, before the
  data directory is opened, and a refusal stops the node with the message
  the RPC gives. A node that starts with enough memory and loses it later
  is as before: the miner's memory is taken when it starts.
- **`restore` reads the words without echo on a terminal,** with the
  library that reads passphrases. A phrase piped in by a script is read as
  a line, as before.

Tested:
- `scarecrowd --mine` with one thread more than the machine's cores stops
  with "this machine can mine with 1 to N threads". On rc.4 the node
  started (stopped by the test after 10 s, on loopback).
- The check itself: threads beyond the cores, none, and too little memory
  are refused with the RPC's messages.
- `restore` on a pseudo-terminal made by util-linux's `script`, with echo
  on: the screen shows the prompt and not the words, and the wallet is
  restored. On rc.4 the screen showed all 24 words. Linux only.

### Q161. A new passphrase has at least 8 characters (2026-12-21)

The audit of rc.4 found (wallet F3) that any passphrase of one character
was taken. A copy of the wallet file can be tried offline, and Argon2id at
64 MiB and 3 passes does not save one like `straw1`: it gives the entropy,
and so every address.

- **`new_passphrase` refuses one shorter than 8 characters**
  (`MIN_PASSPHRASE_CHARS`), counted as characters, not bytes, with the
  reason: anyone with a copy of the file can try short ones until one
  fits. It is asked for before anything is made or shown.
- It is used by `scarecrow-cli new-wallet` and `restore`, and by
  `scarecrow-release create-key`, so a new release key needs one too. A
  key or wallet file with a shorter one, from before, still opens with
  it: the release key already made is not touched.
- The wallet with a window asks the same, in the apps' Q86.

Tested: `new-wallet` and `restore` with `straw1` are refused with the
reason and leave no file; `restore` with 8 characters works. Seven
two-byte letters are too few. On rc.4 `new-wallet` took `straw1`.

### Q162. Windows users can check a release (2026-12-21)

The audit (to-agent/0082, item 16): the download page tells Windows users to
check the Farmer's signature, but `scarecrow-release` was only in the Linux
archive, and the Windows archive was in no signed list. The decision, as
asked: `scarecrow-release.exe` goes in the Windows archive, every file users
download is in the signed list, and the pages say how.

- `release/build-windows.sh` builds `sc-release` too. Like the other two
  programs, `scarecrow-release.exe` started with a double click says that it
  runs in a terminal and waits for Enter.
- `release/list.sh` joins the lists of the builds (`SHA256SUMS` of the Linux
  build, `SHA256SUMS-windows`, and any other list in the folder) into one
  `SHA256SUMS` that names every file of the release, after each build's list
  has checked out. The Farmer signs that one list.
- `release/check-list.sh` checks a release folder as a user meets it: every
  file is in `SHA256SUMS` with its checksum, and each archive holds the
  verifier.
- `scarecrow-release verify` reads a key file that Windows PowerShell 5.1
  wrote with `echo … > file`, which is UTF-16 with a byte order mark, and
  UTF-8 with a mark. Without this, the page's own command failed on Windows
  with "the public key is not text".
- Checking a release with the verifier inside it proves less than checking
  it with one built or checked before. That was already so on Linux, and the
  pages say so. Default: no separate verifier download; the first check can
  use a verifier built from source.

Tested:
- `ci/check-release-list.sh`, in the whole check: a release passes only if
  both archives are in the one list and hold the verifier.
- rc.4's real files failed `release/check-list.sh`: the Windows archive is
  not in `SHA256SUMS`, and holds no `scarecrow-release.exe`.
- `a_key_written_in_windows_powershell_is_read`: UTF-16 in both byte orders,
  UTF-8 with a mark, and CR LF are read; UTF-16 without its mark, or cut
  short, is not. It failed on rc.4.
- `ci/try-verify.ps1`, in the Windows release job: in Windows PowerShell 5.1,
  with the release archive just built, it follows the page's steps 2 and 3
  with a test key and must print `Good signature.`; a changed list must
  fail. On rc.4 it failed: no `scarecrow-release.exe` in the archive.

### Q163. Release files only from passed runs; actions pinned by hash (2026-12-21)

The audit (to-agent/0082, items 18 and 19): the Windows job kept its files
with `if: always()`, before the builds were compared and the node started,
and on pull requests too, whose commit was never merged. And the actions
were pinned by tag, which can be moved.

- The release files are kept by the last steps of their job, after the
  comparison, the start, the double click and the signature check, and
  never from a pull request. Pictures for finding a fault are kept from any
  run, under a name that begins with `pictures-`.
- Every action is pinned by the hash of a commit, with its version in a
  comment: `actions/checkout` v4.4.0, `actions/upload-artifact` v4.6.2.
- `ci/check-workflows.py`, in the whole check, holds both: an action not
  pinned by hash, release files kept from a failed run or a pull request, or
  kept before a later step, and Node.js from `actions/setup-node` in a job
  that builds release files, each fail. On rc.4 it failed on every action
  and on the Windows job's two uploads.
- This repository fetches nothing else unchecked for its builds: NASM is
  fixed by its SHA-256 (`ci/install-nasm.sh`), and the Linux build's image
  by its digest. The apps' Q88 does the same for Node.js and NSIS.

Before the Farmer signs, the run that made the files must be a push or a
run started by hand, at the release's commit, and green: the agent's fetch
script checks that.

### Q164. The anonymity check reads names, tags and signatures (2026-12-21)

Audit item 24, ruled in to-agent/0082 (the operations audit's F7). The
apps' Q94 is the same.

Before, the check required the alias's domain in each commit's emails and a
UTC time, on the current branch only. A commit with the alias's email
but the name "Real Name" passed, as did any tag and any signature. Tried
on rc.4 with the new cases, it missed 9 of 14.

- **Commits,** on every branch: the author and the committer are both
  `Farmer`, with the alias's email, at `+0000`.
- **No signatures.** A signature names its key, and an SSH key the account it
  is registered on. Git shows an SSH signature it cannot check as none
  (`%G?` gives `N` without a list of signers), so the check looks for the
  `gpgsig` header in the commits themselves.
- **Tags:** a tag with a message has the alias as tagger, at `+0000`, and no
  signature. A tag without a message has no tagger and is fine. The history
  scan reads the tags' taggers and messages too, for emails and private
  words.
- `ci/check-anonymity-cases.sh`, in the whole check, tries the check on 14
  small repositories, each with one thing added, and with no git settings of
  the machine.

Not in this item: IPv6 addresses, metadata inside pictures, and a hook
before each push. The agent's push scripts already scan a fresh clone with
the private words before they push.

### Q165. Texts for people say what the code does (2026-12-21)

Audit item 26, ruled in to-agent/0082 (the gaps audit's F7 and F10). The
apps' Q96 does the same for the website and the wallet.

- **The miner needs about 2.5 GB of free memory,** which is
  `MINING_MEMORY`, 2,400 MiB. The README said about 2 GB, and the guide to
  running a node said 2 GB more.
- **Replaced decisions say so.** Q46, Q95, Q96, Q99 and Q102 now begin with
  the ruling that replaced them, as other replaced entries do. Q95 names the
  same Bitcoin block as the strawpaper: the one at T minus 24 hours
  (to-agent/0023).
- `ci/check-figures.sh`, in the whole check, looks for the memory figure as
  it was once said wrongly, and for a ruling at the top of each of those five
  entries.

### Q166. Pictures without metadata, and no machine's IPv6 address (2026-12-21)

Audit item 24, the two additions the designer asked for (to-agent/0090).

- **Pictures:** `ci/anonymity.py pictures` reads every tracked picture, and
  in the history scan every picture in any commit, and refuses one with
  metadata, whatever it holds: in PNG the text, EXIF and time chunks, in JPEG
  EXIF, XMP, IPTC and comments, PNG icons inside an ICO, GIF comments and XMP,
  WebP EXIF and XMP, SVG metadata, and any TIFF. A place or a camera's serial
  can be in any of them, and a picture of ours needs none.
- **IPv6:** the history scan looks for IPv6 addresses as it does for IPv4. It
  refuses global, unique local and link-local ones (the last may hold a
  network card's serial), and leaves loopback and the documentation ranges
  (`2001:db8::/32`, `3fff::/20`). A test of the peer book used `2001:ff::1`, a made-up address outside them; it now uses `3fff:ff::1`, and the scan leaves the old one, which stays in the history.
- The pre-push hook is not needed: the push scripts scan a fresh clone.
- `ci/check-anonymity-cases.sh` has six cases more: a clean picture, one
  with an author, a JPEG with EXIF, a picture removed but still in the
  history, a machine's IPv6 address, and documentation and loopback ones. On
  rc.4's scripts the four that must fail all passed.

### Q167. A release built ahead passes its start check by waiting (2026-12-21)

`ci/check-release-starts.sh` starts the Windows release's node and mines with
it for a moment. Before its network's start, a release computes nothing
until 59 s before the genesis time (Q145), so a release built ahead, as each
candidate is, failed the check, and Q163 keeps files only from green runs.
Now, if the node says it waits, the check holds it to the genesis time it was
built with, 59 s before, stops it and passes. After the start it must compute
hashes, as before. The checks of RandomX's JIT and of memory are unchanged.

### Q168. A network's first minute says nothing about a node's clock (2026-12-23)

Miners begin 59 s before the genesis time, with shares stamped just after it
(Q145). To a right clock those shares are up to a minute ahead, so at rc.5's
start seed 1, whose clock was right, warned at 01:59:51 that its clock was
probably slow. The wallet shows the same warning to everybody who mines.
Now a share stamped up to `TIMESTAMP_FUTURE_LIMIT_SECS` after the genesis
time isn't counted. Later shares are, as before, so a clock that is slow is
still named within the first minutes. No rule about shares changes.

### Q169. A reorganization while a node catches up has tests of its own (2026-12-23)

rc.5's report left this open, and on a young network with few miners it is
likely on the first day. `crates/sc-net/tests/fork_while_syncing.rs` splits a
network after 12 blocks and lets a new node catch up from the lighter side.
It meets the heavier side when it has already taken blocks after the split,
or while it is still before the split, or it knows both sides and the one
behind turns heavier on the way. Each time the new node ends on the heavier
chain, brings the other side there too, counts no offence against anybody,
stops catching up, and the network goes on. No fault was found, and nothing
in the node changed.

### Q170. New rules at a height, and the node that does not know them (2026-12-23)

**The convention** (to-agent/0099). Every change of the rules at a height
raises `SHARE_VERSION` from that height, and leaves the layout of the share
header and the block candidate as it is. A release with the new rules refuses
the old version from the height on: otherwise the old chain, which breaks no
new rule, could win its nodes back. `PROTOCOL_VERSION` is never raised for a
change of the rules: it is compared for equality, so the network would split
on the day people update, and not at the height. This holds for every later
change, the GPU lane and the atomic swaps included. A table of heights comes
with the first release that needs one.

**Before,** a node of today beside a chain with a new kind of transaction
stopped at the block before it, counted offences against every honest peer,
said nothing, and its miner went on alone (to-designer/0129).

**Now** a node that meets a higher share version:
- counts no offence for it and never bans for it: not for a share, not for a
  block, readable or not, and not for a transaction of a higher version. It
  passes none of them on.
- looks at the headers of such blocks once it has every block before them. It
  checks that they link and commit to their candidates, that none is stamped
  over a minute ahead, and that each one's proof of work meets the block
  difficulty it states. It keeps the heaviest chain of them, and follows it
  onto other branches.
- measures the lead of that chain: its work less the work of the node's own
  chain, in blocks at the node's current block difficulty (`newer_lead`).

**What the lead brings** (to-agent/0100, `sc-net/src/lead.rs`):

| The lead has been | without a break for | The node |
|---|---|---|
| at least 6 blocks | 30 minutes | is outdated: it logs "The network has moved on to rules this version doesn't know. Get the newest release." every 10 minutes, and `get_info` has `outdated` |
| at least 30 blocks | 2 hours | is left behind: its miner waits, and `waits_for` is `outdated` |
| below 6 blocks | | is neither, and both times start again from zero |

**Why time, and not the length.** The first version called a node outdated
after 6 newer blocks on a chain with more work than its own, and paused its
miner at once. Six cheap ones on the newest block, the work of three, would
have paused every miner, and then nothing could have made the honest chain the
heavier again: the network would have stood still for good (the designer's
find, to-agent/0100). A chain made up by less than half of the work loses its
lead while the miners go on, and until a node is left behind they do. Whoever
has more than half can do worse already.

**What does not count as time:** more than 5 minutes that the node did not
look, as while a computer sleeps, and time without a peer. The node hears
nothing of its own chain then, so the lead may be long gone.

**An outdated node goes on taking blocks of its own version,** left behind or
not. It only stops mining, and only once it is left behind.

**The stated difficulty has a floor:** half of what LWMA-1 gives after the
same headers. Without one, headers that state a difficulty of 1 would cost
nothing. A change that lowers the block difficulty by more than half, or
changes the proof of work itself, doesn't count for the lead.

**A change of the proof of work** (2026-12-26, to-agent/0118) is a case of its
own. A node that doesn't know it hashes the new headers the old way, they miss
their difficulty, and it can't tell them from headers without any work. Without
more it would mine on alone and say nothing (to-designer/0163). So there is a
hint (`Node::may_be_outdated`):
- **It is on** while more than half of the peers the node dialed itself, and at
  least two, offer blocks of a higher share version whose work it can't confirm
  and claim more work than its own chain has. Peers that dialed in don't count:
  anybody can do that.
- **It goes away** once that is no longer so: the peers leave, offer blocks of
  rules it knows or work it can confirm, or its own chain has more work than
  they claim.
- **It brings** a line in the log every 10 minutes, "Your peers may run newer
  rules. Look for a new release.", and `maybe_outdated` in `get_info`. A node
  that is outdated for sure says only that.
- **It pauses nothing and blames nobody.** Such headers cost nothing to make,
  so whoever runs most of the peers a node dialed can switch the hint on, and
  nothing else.

A header that this node refuses before its hash, because it states less than
the floor, counts for the hint too.

After a restart the times start from zero, so a node left behind mines again
for up to two hours.

### Q171. Pruning looks at the shares beside the old ones only (2026-12-25)

Once a chain was older than 7 days, every new best block made the node walk
over the best share chain of those 7 days, about 60,000 shares, and put them
into a set. It needed that to tell which of the few shares that had just
become too old were on the best chain or listed by it. It took about 65 ms a
block on the build server, and a node that catches up pays it for each block
after the first week.

An uncle is at most 3 below the share that lists it. So only the best chain
from 3 above the highest old share down to the lowest one matters. The store
holds every ancestor of its shares, so a height at which it holds a single
share has the best chain's share, and the walk starts there. With few forks
that is right above the old shares. Blocks are found the same way already
(`BlockIndex::ancestor_at_height`).

**What is kept and what is removed stays the same.** A test compares the plan
with the walk over the whole chain, on random trees with side branches and
uncles. No rule changes, and neither does anything a node stores or sends.

This rests on two things: an uncle is at most `MAX_UNCLE_DEPTH` below the
share that lists it, and the store holds every ancestor of its shares. A
change to either, such as deeper uncles, has to change `Retention::plan` and
its test in the same commit.

### Q172. Shares are hashed ahead once their block is added (2026-12-26)

A share's hash needs the key that the block below it gives. While a node
catches up, shares come before their blocks, so for most of them the key was
not known when they came, and nothing looked again later. Each was then hashed
only after the share before it was added: one hash at a time, whatever the
number of workers. In a test chain of 72 shares, 11 were hashed ahead.

- **What it is now:** such a share is noted under the block it needs
  (`ahead_after`). When the block is added, the noted shares that still wait
  are hashed at once, on all the workers.
- **Q151's limits hold as before:** only shares whose parent came in the same
  answer to a request for catch-up, with at least a quarter of the best
  share's difficulty, and the first hash that misses bans the sender and ends
  the rest.
- **Its size** follows the waiting list: every tick drops the notes of shares
  that no longer wait.
- `NodeStats::hashed_ahead` counts them.

### Q173. A normal worker takes over what an extra one holds too long (2026-12-26)

The extra workers of Q142 run at a low priority. On a computer whose cores are
all busy with something else, they hardly get a turn, and a chain of shares
waits for the slowest hash. A PC with 24 busy threads needed 1,001 seconds to
catch up, and the node got 328 seconds of processor time in them.

- **A takeover:** a normal worker with nothing to do computes the hash that an
  extra worker has held the longest, once that is over 50 ms
  (`TAKE_OVER_AFTER`), about three hashes. Whoever is first answers, and the
  other result is dropped. When the cores are idle this hardly happens. When
  they are busy it costs up to a third more hashes.
- **The extra workers take the least urgent task,** the newest in the queue,
  and only one that no waiting normal worker is about to take.
- **The queue** is the pool's own now, with a wake-up for each kind of worker.
  A pool that is dropped no longer computes what is still queued.

**Q172 and Q173 measured** together, on Linux: a fresh node catches up from
one peer on the same computer, on the test network's chain of 12,275 shares,
pinned to 4 threads. Busy means one endless loop at normal priority for each
thread. The computer is shared, so single runs differ.

| | Before | Q172 | Q172 and Q173 |
| --- | --- | --- | --- |
| Idle, 3 workers | 178 / 195 s | 98 / 127 s | 93 / 123 s |
| Busy, 2 workers | 254 s | 250 s | 271 s |
| Busy, 16 workers | 354 / 461 s | 294 s | 198 / 245 s |

### Q174. A block asks only for the shares it can lack (2026-12-26)

An item whose parent is unknown asked for the parent and the 127 shares behind
it. While a node catches up, 16 blocks come at once and each of them asked, so
most shares came several times: in a test chain of 301 shares, 2,466 were
received.

- **What it is now:** it asks for the shares above the block it builds on, when
  the node has that block or it waits. The two share heights give their number,
  at most 128 as before. What lies below that block is asked for by the block
  itself.
- **If that block is unknown,** it asks for 128 as before.
- **The number is only how much to ask for.** An answer is still checked
  against its request (Q151), and nothing about what is accepted changes. If
  more than 128 shares lie between, the oldest of an answer asks on.

**Measured** as in Q173, both with Q172 and Q173. The data is everything that
went over the computer's own network, so it includes a little of the measuring.

| | Before | Q174 |
| --- | --- | --- |
| Test chain of 301 shares, received | 2,466 | 301 |
| 12,275 shares, data | 21 / 22 MB | 5.3 / 5.4 MB |
| The same, idle, 3 workers | 111 / 115 s | 98 / 98 s |
| The same, busy, 16 workers | 239 s | 229 s |

### Q175. One slot for an earlier peer, and a ban by hand written at once (2026-12-26)

**The anchor.** After a restart a node fills its outbound slots from its peer
list, most recently connected first. Someone who gets a node to connect to
their addresses shortly before it restarts could take all its slots then, and
show it a chain of their own. So one slot is for a peer it has known for
longer.

- **Which peer:** an outbound one, connected for an hour (`ANCHOR_AFTER`), that
  brought a share or block this node lacked. Of those, the one connected the
  longest. Never an address on the machine of a seed: the seeds' slots are for
  newcomers.
- **What it gets:** it is dialed first. While it is away, one outbound slot
  stays free for it, and nobody else of its group is dialed.
- **How long it stays:** its address is stored with the peer list, and is not
  dropped after 10 failed dials as others are, since this node's own connection
  may be what failed. Another peer follows it once it has failed 10 dials in a
  row and such a peer is there. If it is banned, by its address or by its ID
  alone, it is the anchor no longer, at once.
- **A node with a single outbound slot** has none.
- **The stored record** has one byte more. The old form is still read. A node
  put back to 0.1.0 doesn't read the new form, and learns its peers again from
  the seeds.

One slot of eight doesn't stop somebody who holds the other seven, and the
anchor itself could be theirs, if it was useful for an hour and connected
longest. It only makes a restart no better a moment for them than any other.

**A ban by hand,** and lifting one, are on disk when the call returns. They
were written with the peer list, every 10 seconds, so a stop soon after lost
them, as a test of rc.4 showed. The node's own bans are still written with the peer list.

### Q176. A deep fork: its shares wait like its blocks, and the node does switch once it is heavier (2026-12-26)

Two faults in what Q159 says about a fork that leaves the best chain more than
720 blocks below the best block. Both are in 0.1.0.

**1. A lighter deep fork was fetched after all, by way of its shares.** A node
asks its peers for their newest shares every 5 seconds. Shares of a fork lack
their parents and blocks, and each was asked for in turn, down to where the
fork leaves. A peer that stated a cheap fork of 2,100 blocks from genesis as it
was, claiming nothing false, had all of it fetched, hashed and kept. The test of
Q159 met this only when its peer's claim came late, and failed then.

- **What it is now:** a share or block of such a fork isn't taken, whoever sends
  it, while the fork's headers don't hold more work. If its block isn't known,
  the block's height tells: a fork leaves below its own blocks.
- **What waits for it goes too,** and the node remembers up to 16,384 IDs it
  left out (`MAX_LEFT_OUT`), so that the next newest share of that fork isn't
  followed down again. It forgets them every 600 ticks (10 minutes), and when a
  deep fork turns out heavier.
- **Nobody is blamed.** An honest node on a lighter fork states it too. Such an
  answer brings nothing new, so the peer rests as in Q148.
- `NodeStats::left_out` counts them.

**2. A node on the lighter side of a deep fork didn't switch, if plain shares
lie between the blocks, as they do on a real chain.** It asked for 64 blocks of
the heavier fork. They came, and waited for the shares between them. The next
look, a moment later, found none of the 64 added, took that for a peer that
sent nothing, and dropped the fork. In the test it stopped after 122 of 900
blocks and stayed on the lighter chain. Two halves of a network apart for more
than a day would not have come together again. The tests of Q159 have chains of
blocks only.

- **What it is now:** blocks that are asked for, being checked or waiting count
  as on their way. The next 64 are asked for once those are added.
- **The fork is dropped** if none of the last blocks came, or if all were asked
  for, nothing is on its way, and the best chain still isn't on it.
- While they are fetched, the blocks of the heavier fork and the shares on them
  are taken, though they are deep (`HeavierFork`).

`is_deep_fork` now looks at both chains 720 blocks below the best block, not
for the block where they meet. The answer is the same, and a base from long ago
costs no more than a new one.

Tested:
- A node with 2,000 blocks beside a peer that states a cheap fork of 2,100 from
  genesis: none of its blocks or shares are taken, and the node sends fewer than
  100 requests in 100 ticks. The first 128 shares of the fork, each with its
  parent, are left out without a hash. Before, all 2,100 were kept after about
  2,000 requests.
- A node on a chain of 900 blocks with 12 shares before each meets a heavier one
  with 11: it switches, shares and all.
- A fork that leaves 720 blocks below the best block is not deep, and one that
  leaves 721 below is.

### Q177. Uncles across a lost block, from a height on (2026-12-26)

**The problem.** An uncle's parent had to be on the chain of the share that
lists it, 1 to 3 below. When a block is lost to another one, only the first
share of its branch meets that, so the work of all later ones is gone. Whoever
holds blocks back can erase the others' work that way, and gains by it: in a
simulation of this network, from 11% of the hash rate on, if half of the miners
hear the attacker first.

**The rule** (to-agent/0113 and 0114), from the share height
`deep_uncles` on:

1. **The share version is 2** (Q170). Below the height it is 1, and nothing
   changes there.
2. **A share may list an uncle up to 36 below** (`MAX_UNCLE_DEPTH_DEEP`), if
   today's rule allows it, or if its branch lost to a block: the chain of the
   share has a block above the point where the uncle's branch leaves it. The
   uncle is known, no ancestor, and not listed already, as before. A share still
   lists 3 at most.
3. **An uncle that the first rules allow pays as before:** 80% of its work to
   its miner and 20% to who lists it. One that only the new rule allows pays its
   miner 80%, and the rest is burned. Its weight counts in the window's total and
   is nobody's, so those coins never come into being.
4. **It adds its whole work to the chain,** like every uncle.
5. **A node lists them by default.** There is no option to turn that off.

`DEEP_UNCLES_FROM_TESTNET` is `None` until the release with this rule is built:
then at least 48 hours of shares after the planned release, rounded up to a
multiple of 1,000. `DEEP_UNCLES_FROM_MAINNET` stays `None` until it is decided.

**Why 36,** and why the fifth is burned (simulation, 20 runs of 30 days for each
case, half of the miners hear the attacker first):

| | First rules | 36, a fifth to the lister | 36, burned |
|---|---|---|---|
| Holding blocks until rivals come close pays from | 11% | 21% | 28% |
| Holding each block for 30 to 120 seconds pays from | under 10% | 11% | never |
| Honest work lost to a holder of 25% | 23.9% | 1.3% | 1.5% |
| Honest work lost with no attacker, messages of 5 s | 19% | 0.7% | 0.7% |

The attacker's own won races make such uncles, and it collected the fifth for
listing them. Split over the window instead, that fifth would give it a part
again. The price: under such an attack about 4% of the rewards are burned, and
an attacker of 25% who accepts to lose 1.4% of its own pay takes 4.7% from the
others. With no attacker, 0.07% is burned. As a part of what is paid out, an
attacker's part grows with the burning, and in points of all rewards, which is
what its costs stand against, it does not.

**What the rule needs beyond its own words.** The first two are part of it:

- **A branch leaves the chain at most 360 shares below the lister**
  (`MAX_UNCLE_BRANCH`), about an hour. Without a limit, a share of a cheap fork
  from long ago could be an uncle. Some nodes would have it, and others would
  not: they don't take such forks (Q176), or have pruned them. They could never
  check the share that lists it, and the network would split. 360 shares are
  always fewer than the 720 blocks for which a fork is followed. In the
  simulation, with up to 40% of the hash rate, no uncle's branch left the chain
  more than 161 shares below in 39 of 42 runs, and one attack went further in
  each of the other three. With the limit, every run up to 30% ends the same to
  the last share. It also bounds the walk that the check needs.
- **The old version is refused without blame.** Whoever hasn't updated goes on
  with version 1 and knows no better. A ban would keep that node from the
  blocks that tell it that it is outdated. So such shares, blocks and headers
  are passed over (`ShareError::OldVersion`, `is_outdated`), a peer with nothing
  else to offer rests as in Q148, and a node that is updated doesn't wait for
  it, though its chain may have more work.
- **A node that is updated late takes its old blocks off.** Stored blocks
  aren't checked again, so it would have stayed on the old chain for good. When
  the chain loads, shares and blocks whose version isn't the one of their height
  are deleted, after the state is moved back to the best block that is left.
- **A kept uncle keeps its branch and its blocks** (`Retention::plan`,
  `plan_block_pruning`). To check an uncle, a node needs the shares below it
  down to the chain, and the body of the lost block it builds on. Side blocks
  were deleted after 7 days (Q159), so a node that syncs later could not have
  passed the first share that lists such an uncle. Now what a share kept for
  good rests on is kept for good too. Without that, those shares would also have
  stayed undecided for ever, and each pass of pruning would have become as slow
  as before Q171.
- **A deep heavier fork brings its uncles** (Q176). Their branches are on none
  of its blocks, so they were left out as shares of a deep fork, and the switch
  stopped there. What its shares and blocks lack counts as part of it
  (`HeavierFork::needed`).

**To see it:** `get_block` has `burned` in its payouts, and `get_share_window`
and the window at a height have `burned_weight`. Both count in the totals.

Tested:
- Random forks around the height, against the rule written in its own words:
  which lists are valid, what a node lists by itself, and who is paid.
- By hand: 36 and 37 below; 3 below, where only the new rule allows it; a branch
  that leaves 360 and 361 below; one that lost to no block; and the versions on
  both sides of the height.
- Pruning against a look at the whole chain, with depth 36 and the height
  between.
- A node that syncs two weeks later; an old node beside two updated ones; a node
  updated 791 blocks late; and a deep heavier fork with 40 lost blocks.

Measured with `crates/sc-net/tests/replay.rs`, which builds a chain again under
the rules asked for, on 4 workers and with the time of a real hash for each
check. The made-up chain has 1,200 blocks, and every fourth of them beats a
branch of three shares, far more than any network should see:

| | The test network's chain, 16,283 shares: before / with the rule | The made-up chain: before / with the rule |
|---|---|---|
| First sync | 78.8 / 79.7 s | 64.8 / 79.2 s |
| A pass of pruning | 7 / 69 µs, at most 30 / 184 | 7 / 66 µs, at most 34 / 148 |
| On disk | 10.5 / 10.6 MB | 7.3 / 10.8 MB |
| Memory for the chain | the same | the same |
| Of the shares off the chain, pruned | none there | 500 of 600 / 4 of 600 |

The test network's chain has no forks yet, so there the rule only looks. On the
made-up one a node fetches 600 shares and 300 blocks more, most of them one by
one.

### Q178. A header is hashed once, and what waits is not asked for again (2026-12-26)

**What was wrong.** While a node catches up, the blocks of a batch of headers
come at once, and then wait for the shares between them. The node asked for
those shares, at most 16 requests at a time, and once they were in, for the next
headers. Those began at its best block, so most of them were the same as before:
of 64, about 54 on a chain with many forks. It computed their hashes again,
though it still had them (`verified_ahead`), and fetched their blocks again,
though they waited here. The blocks that came again then made it ask for the next
shares, so this waste is what kept the sync going.

- **A header whose hash this node has is not hashed again**
  (`check_header_hashes`). The hash must be for the same share under the same
  key (`ComputedPow::is_of`), and is still held against the block's difficulty.
- **A block that waits is not asked for again.**
- **While more than half of the blocks of the last headers wait, the node asks
  for what they lack, and not for more headers** (`batch_waits`). As soon as one
  request is answered, the next goes out. It asks once for each thing, and the
  tick asks again, as before (Q147). Otherwise a peer that answers with nothing
  would be asked as fast as it answers: 16,000 times in 5 seconds in the test.
  A block that another peer was asked for, because of something it sent by
  gossip, counts as one that waits.
- **Nobody can hold a node up with that for long.** If no block is added for 10
  seconds, or the peer that sent the headers goes or rests (Q148), the headers
  are asked for again, of the best peer there is then.
  The worst a peer can do is to send one block just before each 10 seconds are
  over. A batch is 64 headers and is left at about half, so that lasts for about
  32 blocks, or 5 minutes. Even then the node gains a block in 10 seconds,
  twelve times as fast as the chain grows.

The first line alone would have made things worse. The time for the hashes was
all that slowed the asking down: with them known, the node took 615 batches of
headers instead of 173, mostly the same ones, and the first sync of the
made-up chain under Q177's rule took 93 s instead of 80.

Measured as in Q177, two or three runs each on the made-up chain, one on the other:

| | The test network's chain: before / now | The made-up chain: before / now | The made-up chain with Q177's rule: before / now |
|---|---|---|---|
| First sync | 80.7 / 76.3 s | 65 / 44 s | 79–80 / 52–53 s |
| Hashes | 17,253 / 16,282 | 14,500 / 8,100 | 17,500 / 8,694 |
| Shares and blocks received | 17,311 / 16,498 | 14,600 / 8,200–8,500 | 18,200–18,700 / 9,400–9,600 |
| Requests | 1,581 / 1,454 | 2,000 / 1,140 | 3,250 / 2,030 |

Every share is now hashed exactly once.

Tested (`crates/sc-net/tests/once.rs`):
- A first sync of 160 blocks, every fourth of which beat a branch of three
  shares, computes one hash a share, gets no block again that waits, and fewer
  headers again than there are blocks.
- A peer gives headers and blocks but no shares. It is asked seldom, and the
  node catches up from another one.
- A silent peer owes the node the seed's newest block. The seed isn't asked for
  its header over and over meanwhile.

`fork_while_syncing` failed once on GitHub's Windows runner. The test compared
the two sides after the new node had met both, and by then the new node may have
brought the first one over already. The test allows for that now.

`a_node_on_another_chain_is_dropped_after_the_handshake` failed there once too.
The dropped node dials again every tick or so, and is connected for about 2 ms
each time. The test looked once, and could meet such a moment. It now waits for
the drop, but not as long as the handshake's deadline, which would hide a node
that isn't dropped.

### Q180. A miner looks for new work every 0.1 s, and its threads don't wait (2026-12-26)

**What was wrong.** A miner looked for a new best share after each batch of 256
hashes a thread. On a processor with 190 hashes a second a thread that is every
1.3 s, so half of that on average went into a parent that was out of date. What
it found then was an uncle at best. In the first hours with three miners the
largest one lost 27 of its 41 races, in 17 of which it found the next share
itself, on the other miner's (to-designer/0162). Slow threads paid the most.

**Not a shorter batch.** The designer's word was a batch of about 0.1 s
(to-agent/0118). At the end of each batch every thread stands still until the
slowest is there, and with a hash of 5 ms that is dear, ten times a second:

| Threads | 256 a batch | 20 a batch | 8 a batch |
|---|---|---|---|
| 2 | 772 H/s | 774 H/s (52 ms) | 772 H/s (21 ms) |
| 6 | 1,199 H/s | 1,161 H/s (103 ms) | 1,155 H/s (42 ms) |
| 10 | 1,239 H/s | 1,190 H/s (168 ms) | 1,176 H/s (68 ms) |

**Instead there are no batches** (`Miner::search_while`). The threads hash on
until one finds a nonce or they are told to stop, and the miner looks at the
node every 0.1 s (`LOOK_FOR_WORK_EVERY`) beside them. Each ends with the hash it
is at. So a floor of hashes for very slow threads isn't needed: looking takes
none of their time. Measured on the same server, five runs of 10 s each in
turn, medians:

| Threads | Before | Now |
|---|---|---|
| 2 | 790 H/s | 791 H/s |
| 6 | 1,183 H/s | 1,258 H/s |
| 10 | 1,237 H/s | 1,252 H/s |

- Thread 2 of 16 tries the nonces 2, 18, 34 and so on. Which nonce is found
  first depends on the threads' speed. `Miner::search`, which finds the lowest,
  stays for the tests and `mine_step`.
- Every hash is counted, also in a search that finds something. Before, such a
  search counted the nonces below the one found.

Tested (`crates/sc-node/tests/switch.rs`), with machines that take 20 ms a hash:
- a miner is on a new share within 0.7 s of it, five times in a row. Before, it
  took up to 5 s;
- the threads try each nonce once, without a gap, and every hash is counted;
- a search ends at once with what it finds, and with an error of the look.

After the second update the uncles are counted again over a day, by miner. If
they don't fall to about a quarter, the 0.2 s assumed for the network is wrong
and is measured.

### Q181. Two nodes that dial each other at once both hear each other (2026-12-27)

**What was wrong,** since the first version and in 0.1.0. When two nodes dial
each other at once, both keep one connection and close the other (Q80), and they
did so within a millisecond. Gossip says what it listens to once, on the first
connection to a peer (`libp2p-gossipsub` 0.50.1, `on_connection_established`).
If that was the one closed, and the word had not got through, the other node
never learnt that its peer listens, and sent it no share and no block again, for
as long as the connection lasted. The deaf node got them from other peers, or
by sync some seconds later.

In tests that start four nodes at once it was so for 13 of 360 directions. A
test failed by it on GitHub's Windows machine: a node waited 30 seconds for a
block that was sent once. How often it happens on the network isn't known. Both
nodes must be reachable and dial at the same moment.

- **The connection that is not kept stays open for 5 seconds**
  (`SPARE_CONNECTION_TICKS`). By then both sides have both connections, and
  gossip keeps what it heard on the first. If the kept one closes meanwhile, the
  other goes with it.
- **A peer that this node doesn't know to listen for shares and blocks 30
  seconds after it connected is disconnected** (`LISTEN_DEADLINE_TICKS`), and
  not blamed. A new connection says it again. This also heals a connection to a
  node of an older version, which still closes at once. `not_listening` in the
  node's counters says how often it happened.
- **It is no failed dial.** Only a dial that never connects counts against an
  address, so a deaf anchor (Q175) stays the anchor. The two are connected again
  within a tick, by whichever dials first
  (`a_deaf_anchor_is_let_go_and_stays_the_anchor`).

**Known limit.** Every peer must listen for both shares and blocks. A later kind
of peer that listens to only one of them, or to neither, as a light wallet
might, would be cut every 30 seconds. The rule has to change when such a peer is
built (to-agent/0120).

Tested (`crates/sc-net/tests/protection.rs`): twelve networks of four nodes that
start at once, in which everybody hears everybody long before the 30 seconds;
and a peer that seems deaf, which is let go and heard again after. The tests'
`wait_fully_connected` now waits until all have the others' handshake and are
heard. Before, it slept for 0.6 seconds and hoped.

`a_node_that_catches_up_gets_nearly_every_share_once` (Q174) failed once
meanwhile, with 417 shares received for 301. It does so in 3 of 100 runs, with
this change and without it: once a node has all blocks it may ask for the newest
128 shares though they are on their way already. That is one answer more in a
whole catch-up, so the test allows for it.

### Q182. `get_info` counts the versions that peers say they run (2026-12-27)

A share's version is set by its height and not by who mined it. So it says
nothing about how many have updated before a change of the rules, which is when
it matters (to-designer/0164). The designer chose to count nodes
(to-agent/0119): `peer_versions` in `get_info` gives how many connected peers
say they run each version, by the `agent` of their handshake. Nothing new goes
over the network or onto the chain.

- **It counts nodes, not hash rate,** and anybody can claim any version.
- **Text from strangers is not repeated.** Only what has the form of a version
  of `scarecrowd` is named, such as `0.1.0` or `0.2.0-rc.1`. The rest is
  counted as `other`.
- **At most 8 versions are named,** the most common ones. The others count as
  `other` too, so made-up ones don't make the answer long.

### Q183. Old shares are read from the disk (2027-01-01)

A node held its whole share chain in memory for good, about 9 MB a day: on
90 days 860 MB, and a seed with 2 GB would have been full after four months
(to-designer/0184). The design is in to-designer/0185 and was accepted in
to-agent/0132. No rule, message or answer changes.

- **The floor.** In memory are the shares from a height on, the floor: that of
  the best chain's block 720 below the best one, less a payout window, an
  uncle and its branch (2,160 + 36 + 360 shares). No rule looks further back
  than that from a fork the node would still take (Q176). The floor only
  rises. Every share is on disk, as before.
- **A read below the floor is slower, never different.** `get`, `parent`,
  `children_of` and `ids_at_height` go to the disk, and no walk ends at the
  floor. Nothing outside `ShareStore` knows where it is. Tests hold a chain
  with every share in memory against one with none
  (`sc-chain/tests/old_shares.rs`), and the whole suite passed once with the
  floor above every share, but for one test that was stopped for time.
- **Two more tables,** made from `shares`: `share_heights` gives the IDs at a
  height with the newest block of each (Q149), and `undecided_shares` those
  that pruning has not decided on. So a start reads the shares above the floor
  and no others, and what an earlier pass kept stays kept.
- **No short entries in memory.** The design kept an ID, parent, height, time
  and uncles of every share under 7 days, for pruning. It isn't needed: a pass
  reads about a dozen shares that the one before it did not, and the store
  remembers the last 4,096 it read, and at most twice as many. A payout window
  with its uncles fits.
- **The storage format keeps its number.** Versions up to 0.2.0 don't know the
  tables, so they may write without them. A start compares the number of
  shares with the number listed, and the best block with the one the tables
  were last written for. An older version that adds a share changes the first;
  one that also removes some does so only with a new best block. If either
  differs, the tables are made again.
- **A database error ends the node.** A share that can't be read is not an
  unknown share: a node that took it for one would refuse what others accept.
  So nobody who asks for a share gets such an error as an answer. The node's
  thread ends with it, and `scarecrowd` stops with it as its reason.
- **A damaged share is found when it is read,** no longer at every start.
- **`get_share` and `get_window_at`** find the best chain's share at a height
  from the next height above with a single share, as pruning does (Q171).

Measured against the version before it, on the build server while it did other
work, with the stand-in for RandomX:

| | Before | Now |
|---|---|---|
| Held for a chain of 90 days (785,455 shares, 65,450 blocks) | 860 MB | 174 MB |
| The same while it loads, at the highest | 1,075 MB | 190 MB |
| A start on it | 5.2 s | 0.9 s |
| The first block after a start, for pruning | 3.8 s | 0.05 s |
| A first sync of 15 days from a node of the same version | 164.3 s, 165.2 s | 164.3 s |
| Payouts of an old block, one after the other, in a chain of 15 days | 0.4 ms | 0.9 ms |
| Payouts of old blocks far apart, in the same | 0.7 ms | 8 ms, and up to 20 ms in one of 90 days |

- **Once after an update** the tables are made, which took 11 s for 90 days,
  and the first new block took 33 s, because pruning decides on every share
  again. The node held up to 477 MB meanwhile.
- **The decisions are the same.** On a made-up chain of 90 days with forks, lost
  blocks, uncles across them and pruning (1,064,767 steps, 65,466 blocks), and on the
  public chain's first 62,780 shares, a digest of every best share, best block,
  payout window and number of shares, and of everything stored at the end, came
  out equal (`sc-chain/tests/digest.rs`).
- **What still grows** is the blocks, about 1.3 kB each while they are nearly
  empty. Their bodies on disk are the next step.

### Q184. A release vouches for the work below one block (2027-01-01)

Hashing is nearly all of a first sync's work. The design is in to-designer/0186
and was accepted in to-agent/0132, with the uncles still hashed.

- **A release names one block** at least three days old when it is built, by its
  ID and height (`CHECKPOINT_TESTNET`). A new node takes the work of every
  ancestor of that block's share as checked and hashes the rest: the block's
  own share, every newer one and every uncle. Every other rule is checked, the
  state too. There is no snapshot.
- **The ID is enough.** It is the hash of a header that names the share and the
  block before it, and so on down, so nobody can put in other ancestors. Before
  it fetches blocks, a node asks for the headers up to that height and keeps
  their IDs alone, at most one for each block below it. From then on a vouched
  share vouches for the parent it names.
- **It is no rule.** A chain without that block is followed, every hash checked.
  A peer that doesn't show it is not blamed, and the next one is asked. If none
  of those that say they are that high has it, the log says so in one line. A
  peer has ten seconds and half a second for each answer, so that made-up
  headers can't hold a node up.
- **"Not computed" is stored as that.** `Work` is either a hash or the word of a
  release, with whether the share is a block. The record of such a share begins
  with a byte that is no share version, so a release from before it stops with
  "stored data is corrupt" and doesn't misread it. Records with a hash are
  written as before.
- **A share below the named one is a block exactly if the one above it names it**
  as the newest block (Q149). On the public chain's first 5,038 blocks that
  told every share right.
- **`--check-every-hash`** turns it off, for the seeds and for whoever wants to.
  It counts for what comes from then on: what is stored already isn't hashed
  again.
