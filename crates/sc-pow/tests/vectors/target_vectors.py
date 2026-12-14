#!/usr/bin/env python3
"""Writes target_vectors.txt: whether a hash meets a difficulty.

The rule: a hash meets difficulty D when the hash, read as a 256-bit
little-endian integer, times D is less than 2 to the power 256. Python's
integers have no size limit, so this script states the rule directly and
shares nothing with the limb arithmetic in the Rust code.

Each line: hash_hex difficulty met, with met as 1 or 0.
"""

import hashlib

LIMIT = 1 << 256
U128_MAX = (1 << 128) - 1


def line(value, difficulty):
    met = difficulty != 0 and value * difficulty < LIMIT
    return f"{value.to_bytes(32, 'little').hex()} {difficulty} {1 if met else 0}"


def main():
    out = []

    # Edges of the hash.
    for value in (0, 1, LIMIT - 1, 1 << 255, (1 << 255) - 1, 1 << 128, (1 << 128) - 1):
        for difficulty in (0, 1, 2, 3, 5_000, 60_000, 1 << 64, (1 << 64) - 1, U128_MAX):
            out.append(line(value, difficulty))

    # The exact boundary: the largest hash that meets D, and the one above it.
    boundaries = [1, 2, 3, 7, 5_000, 60_000, 1_000_003, (1 << 64) - 1, 1 << 64,
                  (1 << 64) + 1, (1 << 100) + 12345, U128_MAX - 1, U128_MAX]
    for difficulty in boundaries:
        largest = (LIMIT - 1) // difficulty
        for value in (largest - 1, largest, largest + 1):
            if 0 <= value < LIMIT:
                out.append(line(value, difficulty))
        # Powers of two divide exactly: hash times D equals 2^256 and is not met.
    for bits in (1, 8, 63, 64, 65, 127):
        difficulty = 1 << bits
        exact = LIMIT // difficulty
        for value in (exact - 1, exact, exact + 1):
            out.append(line(value, difficulty))

    # Pseudo-random pairs from SHA-256, which stands in for a random source so
    # the file is the same on every run.
    for index in range(400):
        seed = hashlib.sha256(f"scarecrow target vector {index}".encode()).digest()
        value = int.from_bytes(hashlib.sha256(seed + b"hash").digest(), "little")
        # Shift the hash down so that both outcomes are common.
        value >>= (seed[0] % 130)
        difficulty = int.from_bytes(hashlib.sha256(seed + b"difficulty").digest()[:16], "little")
        difficulty >>= (seed[1] % 128)
        out.append(line(value, difficulty))
        # And a difficulty close to the boundary for this hash.
        if value:
            near = (LIMIT - 1) // value
            for difficulty in (near - 1, near, near + 1):
                if 0 < difficulty <= U128_MAX:
                    out.append(line(value, difficulty))

    print("\n".join(out))


if __name__ == "__main__":
    main()
