//! The valid blocks a node knows, held in memory.
//!
//! Every block in the index has passed the block rules, and so have all its
//! ancestors. The index holds the blocks and what was worked out from them,
//! but not the state after each one: [`crate::chain::Chain`] keeps the best
//! block's state, and finds any other block's state from the stored changes
//! (see [`crate::storage`]).

use std::collections::BTreeMap;

use sc_pow::difficulty::{BLOCK_PARAMS, DifficultyError, WindowEntry, next_block_difficulty};
use sc_pow::randomx_key_height;
use sc_primitives::{Block, Hash256, Hashes};
use sc_sharechain::{KnownBlocks, PrevBlock};

use crate::storage::BlockRecord;

/// A block in the index, with what the node worked out when it checked it.
#[derive(Clone, Debug)]
pub struct StoredBlock {
    pub(crate) id: Hash256,
    pub(crate) block: Block,
    pub(crate) cumulative_difficulty: u128,
    pub(crate) next_block_difficulty: Result<u128, DifficultyError>,
    pub(crate) randomx_key_for_children: Hash256,
    pub(crate) arrival: u64,
}

impl StoredBlock {
    /// The block's ID, which is the ID of its share.
    pub fn id(&self) -> &Hash256 {
        &self.id
    }

    /// The block.
    pub fn block(&self) -> &Block {
        &self.block
    }

    /// The block's height in the main chain.
    pub fn height(&self) -> u64 {
        self.block.candidate.height
    }

    /// The block's timestamp, which is its share's timestamp.
    pub fn timestamp(&self) -> u64 {
        self.block.share_header.timestamp
    }

    /// The block difficulty of this block and all its ancestors, added up.
    /// The genesis block counts for nothing.
    pub fn cumulative_difficulty(&self) -> u128 {
        self.cumulative_difficulty
    }

    /// The block difficulty required of a child of this block: the LWMA-1
    /// result for it.
    pub fn next_block_difficulty(&self) -> Result<u128, DifficultyError> {
        self.next_block_difficulty
    }

    /// The RandomX key of a child of this block: the ID of the key block on
    /// this block's chain.
    pub fn randomx_key_for_children(&self) -> &Hash256 {
        &self.randomx_key_for_children
    }

    /// The position of this block in the order this node received blocks.
    /// It breaks ties in fork choice and is not part of consensus.
    pub fn arrival(&self) -> u64 {
        self.arrival
    }

    /// What this node stores of the block.
    pub fn record(&self) -> BlockRecord {
        BlockRecord {
            block: self.block.clone(),
            cumulative_difficulty: self.cumulative_difficulty,
            arrival: self.arrival,
        }
    }
}

/// The valid blocks a node knows.
#[derive(Clone, Debug)]
pub struct BlockIndex {
    blocks: BTreeMap<Hash256, StoredBlock>,
    /// The IDs of the blocks at each height, in order of arrival.
    by_height: BTreeMap<u64, Hashes>,
    genesis_id: Hash256,
}

impl BlockIndex {
    /// An index that holds only the genesis block.
    pub fn new(genesis_id: Hash256, genesis: Block) -> BlockIndex {
        let mut index = BlockIndex {
            blocks: BTreeMap::new(),
            by_height: BTreeMap::new(),
            genesis_id,
        };
        index.insert(genesis_id, genesis, 0, 0);
        index
    }

    /// Adds a block that has passed every rule, with the cumulative
    /// difficulty of its chain and its arrival number. Its parent is already
    /// in the index, unless it is the genesis block.
    pub(crate) fn insert(
        &mut self,
        id: Hash256,
        block: Block,
        cumulative_difficulty: u128,
        arrival: u64,
    ) -> &StoredBlock {
        let parent = self.blocks.get(&block.candidate.prev_block);
        let randomx_key_for_children =
            self.randomx_key_for_children_of(&id, block.candidate.height, parent);

        let mut window = parent.map_or_else(Vec::new, |parent| self.difficulty_window(parent));
        window.push(WindowEntry {
            timestamp: block.share_header.timestamp,
            difficulty: block.candidate.block_difficulty,
        });
        let full = BLOCK_PARAMS.window as usize + 1;
        if window.len() > full {
            window.remove(0);
        }

        let stored = StoredBlock {
            id,
            block,
            cumulative_difficulty,
            next_block_difficulty: next_block_difficulty(&window),
            randomx_key_for_children,
            arrival,
        };
        if !self.blocks.contains_key(&id) {
            self.by_height.entry(stored.height()).or_default().push(id);
        }
        self.blocks.entry(id).or_insert(stored)
    }

    /// Removes a block that pruning chose. The genesis block is never
    /// removed; pruning removes a block's children before it (Q159).
    pub(crate) fn remove(&mut self, id: &Hash256) {
        if *id == self.genesis_id {
            return;
        }
        if let Some(block) = self.blocks.remove(id)
            && let Some(ids) = self.by_height.get_mut(&block.height())
        {
            ids.retain(|other| other != id);
            if ids.is_empty() {
                self.by_height.remove(&block.height());
            }
        }
    }

    /// The IDs of the blocks that build on `block`.
    pub fn children<'a>(&'a self, block: &'a StoredBlock) -> impl Iterator<Item = &'a Hash256> {
        self.ids_at_height(block.height() + 1)
            .iter()
            .filter(move |child| {
                self.blocks
                    .get(*child)
                    .is_some_and(|child| child.block.candidate.prev_block == block.id)
            })
    }

    /// Every block, in order of ID.
    pub fn iter(&self) -> impl Iterator<Item = &StoredBlock> {
        self.blocks.values()
    }

    /// The IDs of the blocks at a height, in order of arrival.
    pub fn ids_at_height(&self, height: u64) -> &[Hash256] {
        self.by_height.get(&height).map_or(&[], Hashes::as_slice)
    }

    /// The block both chains share that is highest: the last common
    /// ancestor of the blocks `a` and `b`, or one of them if it is an
    /// ancestor of the other.
    pub fn common_ancestor(&self, a: &Hash256, b: &Hash256) -> Option<&StoredBlock> {
        let mut a = self.blocks.get(a)?;
        let mut b = self.blocks.get(b)?;
        while a.height() > b.height() {
            a = self.parent(a)?;
        }
        while b.height() > a.height() {
            b = self.parent(b)?;
        }
        while a.id != b.id {
            a = self.parent(a)?;
            b = self.parent(b)?;
        }
        Some(a)
    }

    /// The RandomX key of a child of the block `id` at `height`.
    ///
    /// The key of a candidate at height h is the ID of the block at height
    /// `randomx_key_height(h)` on its chain. That height changes once in
    /// 2,048 blocks, so most blocks hand their children the key they were
    /// mined under. Only when it changes does this walk back to the new key
    /// block.
    fn randomx_key_for_children_of(
        &self,
        id: &Hash256,
        height: u64,
        parent: Option<&StoredBlock>,
    ) -> Hash256 {
        let key_height = randomx_key_height(height.saturating_add(1));
        if key_height == height {
            return *id;
        }
        match parent {
            // The genesis block: its children are mined under its own ID.
            None => *id,
            Some(parent) if randomx_key_height(height) == key_height => {
                parent.randomx_key_for_children
            }
            Some(parent) => *self
                .ancestor_at_height(&parent.id, key_height)
                .expect("the key block is an ancestor, and every ancestor is in the index")
                .id(),
        }
    }

    /// The ID of the genesis block.
    pub fn genesis_id(&self) -> &Hash256 {
        &self.genesis_id
    }

    /// How many blocks the index holds, the genesis block included.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// Whether the index holds no block. It always holds the genesis block.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// The block with this ID, if the index holds it.
    pub fn get(&self, id: &Hash256) -> Option<&StoredBlock> {
        self.blocks.get(id)
    }

    /// The parent of a block. The genesis block has none.
    pub fn parent(&self, block: &StoredBlock) -> Option<&StoredBlock> {
        if block.id == self.genesis_id {
            return None;
        }
        self.blocks.get(&block.block.candidate.prev_block)
    }

    /// A block and then its ancestors, newest first, ending with the genesis
    /// block.
    pub fn chain_from<'a>(&'a self, id: &Hash256) -> impl Iterator<Item = &'a StoredBlock> {
        let mut next = self.blocks.get(id);
        std::iter::from_fn(move || {
            let current = next?;
            next = self.parent(current);
            Some(current)
        })
    }

    /// The block at `height` on the chain that ends at the block `id`.
    ///
    /// The index holds every ancestor of its blocks. So where it knows one
    /// block at a height, that block is on every chain that reaches higher,
    /// and the walk back starts there instead of at `id`.
    pub fn ancestor_at_height(&self, id: &Hash256, height: u64) -> Option<&StoredBlock> {
        let tip = self.blocks.get(id)?;
        let start = (height..tip.height())
            .find_map(|above| match self.ids_at_height(above) {
                [only] => Some(only),
                _ => None,
            })
            .unwrap_or(id);
        self.chain_from(start)
            .take_while(|block| block.height() >= height)
            .find(|block| block.height() == height)
    }

    /// The difficulty window that ends at `tip`: the last 61 blocks of its
    /// chain, or every block from the genesis block on while the chain is
    /// shorter. Oldest first.
    pub fn difficulty_window(&self, tip: &StoredBlock) -> Vec<WindowEntry> {
        let full = BLOCK_PARAMS.window as usize + 1;
        let mut window: Vec<WindowEntry> = self
            .chain_from(&tip.id)
            .take(full)
            .map(|block| WindowEntry {
                timestamp: block.timestamp(),
                difficulty: block.block.candidate.block_difficulty,
            })
            .collect();
        window.reverse();
        window
    }
}

impl KnownBlocks for BlockIndex {
    /// What the share rules need to know about a block.
    ///
    /// A block whose window gives no LWMA-1 result counts as unknown here,
    /// because nothing can build on it. That takes a first timestamp before
    /// 1970 plus two minutes or a difficulty sum past 128 bits, and no valid
    /// chain has either.
    fn prev_block(&self, id: &Hash256) -> Option<PrevBlock> {
        let block = self.blocks.get(id)?;
        Some(PrevBlock {
            height: block.height(),
            next_block_difficulty: block.next_block_difficulty.ok()?,
            randomx_key: block.randomx_key_for_children,
        })
    }
}
