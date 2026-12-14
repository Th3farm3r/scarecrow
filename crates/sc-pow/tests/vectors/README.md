# Proof-of-work test vectors

Every expected value here was computed by something other than the Rust code
under test. `ci/check.sh` regenerates the RandomX and LWMA-1 vectors and fails
if they differ from the committed files.

| File | What it holds | Written by |
| --- | --- | --- |
| `randomx_scarecrow.txt` | RandomX v1.2.3 hashes under the salt `ScarecrowTestRX`: name, key, input, hash | `randomx_vectors.cpp`, run by `ci/check-randomx.sh` |
| `randomx_reference.txt` | The six hash tests of RandomX's own test program, under the upstream salt | Copied from `src/tests/tests.cpp` of RandomX v1.2.3 |
| `lwma1_reference.cpp` | The LWMA-1 reference function, unchanged | Published by its author. See below. |
| `lwma1_blocks.txt`, `lwma1_shares.txt` | LWMA-1 results for a window of 60 at 120 seconds, and of 120 at 10 seconds | `lwma1_vectors.cpp`, run by `ci/check-lwma.sh` |
| `target_vectors.txt` | Whether a hash meets a difficulty: hash, difficulty, 1 or 0 | `target_vectors.py` |

## RandomX

`randomx_vectors.cpp` calls the RandomX library through its C interface and
shares no code with the Rust binding. It hashes each input twice, with the
compiler and with the interpreter, and stops if the two disagree or if the
floating point rounding mode is not restored.

The first vector is the node's startup self-test. The next six use the keys and
inputs of RandomX's own hash tests. Under the upstream salt they give the
hashes in `randomx_reference.txt`. Under the Scarecrow salt every one differs.

`ci/check-randomx.sh` also builds RandomX unchanged and runs its own test
program, which must pass all 95 tests.

## LWMA-1

`lwma1_reference.cpp` is the code block under the heading "LWMA-1" in issue 3,
"LWMA difficulty algorithm", of the `zawy12/difficulty-algorithms` repository on
GitHub, under the MIT licence as its first lines state. It was fetched on
2026-12-14, when the issue was last edited on 2026-04-05. The only change is to
the line endings, from CRLF to LF. Its SHA-256 is
`83c776735e6a1388941f81d2e2d7da40f12198a6df2ba0001003bed4b44dac23`, which
`ci/check-lwma.sh` checks.

`lwma1_vectors.cpp` includes that file twice without editing it:

- as written, with the 64-bit integers the reference declares;
- widened, with a macro that makes every `uint64_t` a 128-bit integer.
  Scarecrow difficulties are 128-bit, so this is the arithmetic the Rust code
  follows.

Each line is `name N T as_written widened timestamps cumulative_difficulties`.
`as_written` is `-` when the inputs need more than 64 bits. It is
`wrapped:<value>` when the reference's own 64-bit arithmetic overflowed, which
happens for the block parameters when the average difficulty is between about
4.2e11 and 8.6e11. On every other vector the generator requires the two builds
to agree. The Rust code must equal `widened` on every vector.

## Difficulty target

`target_vectors.py` states the rule with Python's unbounded integers: a hash,
read as a 256-bit little-endian integer, times the difficulty must be less
than 2 to the power 256.

## Regenerating

```
REGENERATE=1 ci/check-randomx.sh
REGENERATE=1 ci/check-lwma.sh
python3 crates/sc-pow/tests/vectors/target_vectors.py > crates/sc-pow/tests/vectors/target_vectors.txt
```
