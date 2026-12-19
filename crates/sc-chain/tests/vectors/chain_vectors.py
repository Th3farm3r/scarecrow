# Writes chain_vectors.txt. Run: python3 chain_vectors.py > chain_vectors.txt
#
# Independent vectors for the genesis block and for the division of a miner
# pool. Everything is built here from the specification's own words, with
# Python's integers and its standard SHA3-256. Nothing is shared with the
# Rust code.
import hashlib

sha3 = lambda data: hashlib.sha3_256(data).digest()
u8 = lambda n: n.to_bytes(1, "little")
u32 = lambda n: n.to_bytes(4, "little")
u64 = lambda n: n.to_bytes(8, "little")
u128 = lambda n: n.to_bytes(16, "little")

# --- Genesis ---------------------------------------------------------------------
GENESIS_TIMESTAMP = 1797710400  # 2026-12-19 20:00:00 UTC
GENESIS_NOTE = b"Scarecrow rehearsal of 0.1.0-rc.3. This is not the test network. Bitcoin 980756 0000000000000000000116f7b90cec3fde3c631357d8393b14dc930f3936a37b."
EMPTY_STATE_ROOT = b"SPARSE_MERKLE_PLACEHOLDER_HASH__"
treasury = b"\x00" + sha3(b"scarecrow/treasury")

# The candidate, in Borsh, fields in the order the specification lists them.
candidate = (
    u64(0)                 # height
    + sha3(GENESIS_NOTE)   # prev_block: the hash of the note
    + sha3(b"")            # tx_root of no transactions
    + EMPTY_STATE_ROOT     # state_root of the empty state
    + u128(0)              # block_difficulty: no proof of work
)
header = (
    u8(1)                  # version
    + u32(2)               # chain_id of the test network
    + u64(0)               # share_height
    + bytes(32)            # prev_share: none
    + u32(0)               # uncles: an empty list
    + treasury             # miner
    + u128(0)              # share_difficulty: no proof of work
    + u64(GENESIS_TIMESTAMP)
    + sha3(candidate)      # block_commitment
    + u64(0)               # nonce
)
print("GENESIS_CANDIDATE", candidate.hex())
print("GENESIS_HEADER", header.hex())
print("GENESIS_ID", sha3(header).hex())

# --- Payouts -----------------------------------------------------------------------
# Each line: PAYOUT, name, miner pool, index of the block's miner, the weights
# of miners 0, 1, 2 and so on, then what each miner is paid. A weight of zero
# means the miner is not in the window.
def payouts(pool, weights, block_miner):
    count = max(len(weights), block_miner + 1)
    paid = [0] * count
    total = sum(weights)
    if total > 0:
        for i, weight in enumerate(weights):
            paid[i] = pool * weight // total
    paid[block_miner] += pool - sum(paid)
    assert sum(paid) == pool
    return paid

def emit(name, pool, weights, block_miner):
    paid = payouts(pool, weights, block_miner)
    join = lambda numbers: ",".join(str(n) for n in numbers) or "-"
    print("PAYOUT", name, pool, block_miner, join(weights), join(paid))

# One miner, with and without being the block's miner.
emit("one_miner", 41667, [5000], 0)
emit("one_miner_other_block_miner", 41667, [5000], 1)
# Many miners.
emit("two_equal", 900000000, [5000, 5000], 0)
emit("three_to_one", 900000000, [15000, 5000], 1)
emit("thirds_leave_dust", 1000, [1, 1, 1], 2)
emit("thirds_dust_to_outsider", 1000, [1, 1, 1], 3)
emit("seven_miners", 900000001, [5000, 4950, 12345, 1, 99999, 77, 31337], 4)
# A window with uncles: one share of 5,000 by miner 0, one of 5,000 by miner 1
# that includes an uncle of 5,000 mined by miner 2.
emit("with_uncle", 41667, [5000, 5000 + 1000, 4000], 1)
emit("uncle_of_odd_difficulty", 900000000, [4950, 4950 + 990, 3960], 0)
# An empty window: the block's miner receives the whole pool.
emit("empty_window", 41667, [], 0)
emit("empty_window_miner_3", 900000000, [], 3)
# No pool at all, as at height 0.
emit("zero_pool", 0, [5000, 5000], 0)
# A pool smaller than the number of miners: every part rounds to zero.
emit("pool_of_2_among_5", 2, [1, 1, 1, 1, 1], 4)
# A miner whose weight rounds to nothing.
emit("tiny_weight", 900000000, [1, 10**12], 1)
# Large numbers: a pool at the 64-bit limit, and weights near it.
emit("largest_pool", 2**64 - 1, [2**63, 2**63 - 1, 12345], 2)
emit("large_weights", 900000000, [2**64 - 1, 2**64 - 1, 2**63], 0)

# A fixed pseudo-random run.
state = 0x5ca2ec20
def rand(limit):
    global state
    state = (state * 6364136223846793005 + 1442695040888963407) % 2**64
    return (state >> 33) % limit
for case in range(200):
    count = 1 + rand(12)
    weights = [rand(3) and (1 + rand(10**(1 + rand(12)))) for _ in range(count)]
    pool = rand(10**(1 + rand(18)))
    emit("random_%d" % case, pool, weights, rand(count + 1))
