# Writes crypto_vectors.txt. Run: python3 crypto_vectors.py > crypto_vectors.txt
#
# Independent vectors for IDs and addresses. SHA3-256 comes from Python's
# standard library, and Bech32m is written here from the BIP-350 reference.
# Nothing is shared with the Rust implementation.
# Each output line is: name, value.
import hashlib, json, os

HERE = os.path.dirname(os.path.abspath(__file__))
sha3 = lambda data: hashlib.sha3_256(data).digest()

# --- Bech32m, after the BIP-350 reference implementation -------------------
CHARSET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
BECH32M_CONST = 0x2bc830a3

def polymod(values):
    generator = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3]
    chk = 1
    for value in values:
        top = chk >> 25
        chk = (chk & 0x1ffffff) << 5 ^ value
        for i in range(5):
            chk ^= generator[i] if ((top >> i) & 1) else 0
    return chk

def hrp_expand(hrp):
    return [ord(x) >> 5 for x in hrp] + [0] + [ord(x) & 31 for x in hrp]

def to_5_bit_groups(data):
    acc, bits, out = 0, 0, []
    for byte in data:
        acc = (acc << 8) | byte
        bits += 8
        while bits >= 5:
            bits -= 5
            out.append((acc >> bits) & 31)
    if bits:
        out.append((acc << (5 - bits)) & 31)
    return out

def bech32m(hrp, data):
    groups = to_5_bit_groups(data)
    mod = polymod(hrp_expand(hrp) + groups + [0] * 6) ^ BECH32M_CONST
    checksum = [(mod >> 5 * (5 - i)) & 31 for i in range(6)]
    return hrp + "1" + "".join(CHARSET[d] for d in groups + checksum)

# Self-check against a valid Bech32m string from BIP-350.
assert bech32m("a", b"") == "a1lqfn3a"

# --- IDs of the golden structures of sc-primitives ---------------------------
golden = {}
with open(os.path.join(HERE, "../../../sc-primitives/tests/vectors/borsh_golden.txt")) as f:
    for line in f:
        name, _, hex_bytes = line.split()
        golden[name] = bytes.fromhex(hex_bytes)

print("TRANSACTION_ID", sha3(golden["TRANSACTION"]).hex())
print("SHARE_ID", sha3(golden["SHARE_HEADER"]).hex())
print("BLOCK_CANDIDATE_ID", sha3(golden["BLOCK_CANDIDATE"]).hex())

# --- Addresses -----------------------------------------------------------------
treasury = b"\x00" + sha3(b"scarecrow/treasury")
print("TREASURY_BYTES", treasury.hex())
print("TREASURY_TESTNET", bech32m("tscrw", treasury))
print("TREASURY_MAINNET", bech32m("scrw", treasury))

with open(os.path.join(HERE, "acvp_ml_dsa_87_keygen.json")) as f:
    first = json.load(f)["tests"][0]
public_key = bytes.fromhex(first["pk"])
address = b"\x03" + sha3(b"\x03" + public_key)
print("KEY_SEED", first["seed"].lower())
print("KEY_ADDRESS_BYTES", address.hex())
print("KEY_ADDRESS_TESTNET", bech32m("tscrw", address))
print("KEY_ADDRESS_MAINNET", bech32m("scrw", address))

# --- Merkle roots, after RFC 6962 section 2.1, with SHA3-256 ------------------
def merkle_root(entries):
    if len(entries) == 0:
        return sha3(b"")
    if len(entries) == 1:
        return sha3(b"\x00" + entries[0])
    k = 1
    while k * 2 < len(entries):
        k *= 2
    return sha3(b"\x01" + merkle_root(entries[:k]) + merkle_root(entries[k:]))

# Entry i is the hash of the one byte i.
for count in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 100]:
    entries = [sha3(bytes([i])) for i in range(count)]
    print("MERKLE_ROOT_%d" % count, merkle_root(entries).hex())
