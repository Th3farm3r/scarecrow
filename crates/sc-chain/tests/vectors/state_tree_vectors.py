# Writes state_tree_vectors.txt. Run: python3 state_tree_vectors.py > state_tree_vectors.txt
#
# Independent vectors for the root of the state tree. This file states the
# tree as a plain binary sparse Merkle tree and shares nothing with the Rust
# code or with the `jmt` crate. SHA3-256 comes from Python's standard library.
#
# The tree:
# - An entry sits at the SHA3-256 hash of its key bytes, read bit by bit from
#   the most significant bit of the first byte.
# - A subtree with no entry has the fixed hash PLACEHOLDER.
# - A subtree with exactly one entry has the hash of that leaf:
#   SHA3-256("JMT::LeafNode" + key hash + SHA3-256(value)).
# - Any other subtree has SHA3-256("JMT::IntrnalNode" + left + right).
#   The spelling "Intrnal" is the `jmt` crate's.
#
# Each output line is: name, root, then the entries as key:value in hex,
# separated by commas, or "-" when there are none.
import hashlib

sha3 = lambda data: hashlib.sha3_256(data).digest()
PLACEHOLDER = b"SPARSE_MERKLE_PLACEHOLDER_HASH__"

def bit(key_hash, depth):
    return (key_hash[depth // 8] >> (7 - depth % 8)) & 1

def subtree(leaves, depth):
    if len(leaves) == 0:
        return PLACEHOLDER
    if len(leaves) == 1:
        key_hash, value = leaves[0]
        return sha3(b"JMT::LeafNode" + key_hash + sha3(value))
    left = [leaf for leaf in leaves if bit(leaf[0], depth) == 0]
    right = [leaf for leaf in leaves if bit(leaf[0], depth) == 1]
    return sha3(b"JMT::IntrnalNode" + subtree(left, depth + 1) + subtree(right, depth + 1))

def tree_root(entries):
    return subtree([(sha3(key), value) for key, value in entries], 0)

def emit(name, entries):
    text = ",".join(key.hex() + ":" + value.hex() for key, value in entries) or "-"
    print(name, tree_root(entries).hex(), text)

def entry(i):
    # Keys of 2 to 42 bytes and values of 1 to 20 bytes, fixed by the index.
    # A key starts with its index, so no two are equal.
    seed = sha3(b"entry" + i.to_bytes(4, "little"))
    key = (i.to_bytes(2, "little") + seed * 2)[: 2 + seed[0] % 41]
    value = sha3(seed)[: 1 + seed[1] % 20]
    return (key, value)

for count in [0, 1, 2, 3, 4, 5, 8, 16, 17, 50, 300]:
    emit("random_%d" % count, [entry(i) for i in range(count)])

# Two keys whose hashes share at least their first 20 bits, so the two leaves
# sit under a long run of nodes that have one empty side.
seen = {}
pair = None
i = 0
while pair is None:
    key = b"deep" + i.to_bytes(4, "little")
    prefix = int.from_bytes(sha3(key)[:3], "big") >> 4
    if prefix in seen:
        pair = (seen[prefix], key)
    seen[prefix] = key
    i += 1
emit("deep_pair", [(pair[0], b"\x01"), (pair[1], b"\x02")])
emit("deep_pair_and_others", [(pair[0], b"\x01"), (pair[1], b"\x02")] + [entry(i) for i in range(6)])

# The layout of the state: a balance, an authentication record and a bucket.
address = bytes([1]) + bytes(range(32))
emit("state_layout", [
    (b"\x01" + address, (500).to_bytes(8, "little")),
    (b"\x02" + address, (3).to_bytes(8, "little") + b"\x00"),
    (b"\x03" + (7).to_bytes(8, "little") + address, (90).to_bytes(8, "little")),
])
