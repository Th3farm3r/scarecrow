# Test vectors for `sc-chain`

Both files are written by the scripts beside them. Each script works from the
specification's own words with Python's integers and its standard SHA3-256,
and shares nothing with the Rust code.

| File | Script | Holds |
| --- | --- | --- |
| `state_tree_vectors.txt` | `state_tree_vectors.py` | Roots of a binary sparse Merkle tree in which a subtree with one entry is replaced by that entry's leaf. The state root must equal them, so the `jmt` crate is checked against a second statement of the tree. |
| `chain_vectors.txt` | `chain_vectors.py` | The genesis candidate, header and ID, built byte by byte, and 216 divisions of a miner pool: one miner, many miners, uncles, an empty window, large numbers and 200 pseudo-random cases. |

To regenerate a file, run its script and compare:

```
python3 chain_vectors.py | diff - chain_vectors.txt
python3 state_tree_vectors.py | diff - state_tree_vectors.txt
```
