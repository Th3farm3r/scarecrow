"""Generates recovery.json: recovery phrase and key seed vectors for the wallet.

The phrases are the 24-word English vectors published with the BIP39
reference implementation (vectors.json in trezor/python-mnemonic). The key
seeds are computed here with Python's own HMAC and SHA3-256, so neither
shares code with the wallet:

    python3 generate.py path/to/vectors.json > recovery.json
"""

import hashlib
import hmac
import json
import sys

SALT = b"scarecrow/wallet/v2"
INDICES = [0, 1, 2, 255, 256, 4294967295]


def hkdf_sha3_256(ikm: bytes, info: bytes) -> bytes:
    """RFC 5869 with SHA3-256, for 32 bytes of output: one block."""
    prk = hmac.new(SALT, ikm, hashlib.sha3_256).digest()
    return hmac.new(prk, info + b"\x01", hashlib.sha3_256).digest()


with open(sys.argv[1], encoding="utf-8") as published:
    english = json.load(published)["english"]

vectors = []
for entropy_hex, phrase, _seed, _xprv in english:
    if len(entropy_hex) != 64:
        continue
    entropy = bytes.fromhex(entropy_hex)
    vectors.append(
        {
            "entropy": entropy_hex,
            "phrase": phrase,
            "seeds": [
                {"index": i, "seed": hkdf_sha3_256(entropy, i.to_bytes(4, "little")).hex()}
                for i in INDICES
            ],
        }
    )
json.dump(
    {
        "source": "phrases: BIP39 reference vectors (trezor/python-mnemonic vectors.json); "
        "seeds: Python hashlib and hmac",
        "vectors": vectors,
    },
    sys.stdout,
    indent=2,
)
print()
