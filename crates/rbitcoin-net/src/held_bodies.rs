//! Never-confirmed side-branch bodies, behind a lock that does not leave
//! this file.
//!
//! [`HeldBodies`] hands out copies, never a guard, and calls nothing while it
//! holds the lock. A caller can neither read the map twice at once nor take
//! another lock under it, so the lock needs no place in
//! [`crate::lock_order`].

use bitcoin::{Block, BlockHash};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

/// One held body. A copy shares the block.
#[derive(Clone)]
pub struct HeldRow {
    pub block: Arc<Block>,
    /// First-seen order: equal work goes to the lower one.
    seq: u64,
    /// The session bit recorded with the hold.
    pub waive: bool,
}

struct Rows {
    by_hash: HashMap<BlockHash, HeldRow>,
    next_seq: u64,
}

/// Never-confirmed side-branch bodies plus first-seen seq (equal-work FIFO).
pub struct HeldBodies(RwLock<Rows>);

impl HeldBodies {
    pub const CAP: usize = 320;
    pub const STALE_BELOW: u32 = 288;
    /// One honest max block. A larger body is not held.
    pub const MAX_BLOCK_SERIALIZED: usize = 4_000_000;

    pub(crate) fn new() -> Self {
        Self(RwLock::new(Rows {
            by_hash: HashMap::new(),
            next_seq: 1,
        }))
    }

    pub fn get(&self, hash: &BlockHash) -> Option<Arc<Block>> {
        let rows = self.0.read().unwrap();
        rows.by_hash.get(hash).map(|row| Arc::clone(&row.block))
    }

    /// Session waive bit recorded with the first hold. Absent is strict.
    pub fn waive(&self, hash: &BlockHash) -> bool {
        let rows = self.0.read().unwrap();
        rows.by_hash.get(hash).is_some_and(|row| row.waive)
    }

    pub fn count(&self) -> usize {
        self.0.read().unwrap().by_hash.len()
    }

    pub fn contains(&self, hash: &BlockHash) -> bool {
        self.0.read().unwrap().by_hash.contains_key(hash)
    }

    pub fn hashes(&self) -> Vec<BlockHash> {
        self.0.read().unwrap().by_hash.keys().copied().collect()
    }

    /// Every held body, as of one look at the map.
    pub fn rows(&self) -> Vec<(BlockHash, HeldRow)> {
        let rows = self.0.read().unwrap();
        rows.by_hash.iter().map(|(h, r)| (*h, r.clone())).collect()
    }

    /// First-seen order of `hash`, last when it is not held.
    pub fn seq(&self, hash: &BlockHash) -> u64 {
        let rows = self.0.read().unwrap();
        rows.by_hash.get(hash).map_or(u64::MAX, |row| row.seq)
    }

    pub fn insert(&self, block: Arc<Block>, keep: &HashSet<BlockHash>, waive: bool) {
        let hash = block.block_hash();
        let nbytes = block.total_size();
        let mut rows = self.0.write().unwrap();
        if let Some(row) = rows.by_hash.get_mut(&hash) {
            // A later trusted-session hold may waive. A local hold does not clear it.
            if waive {
                row.waive = true;
            }
            return;
        }
        if nbytes > Self::MAX_BLOCK_SERIALIZED {
            return;
        }
        while rows.by_hash.len() >= Self::CAP {
            let oldest = |kept: bool| {
                rows.by_hash
                    .iter()
                    .filter(|(h, _)| kept || !keep.contains(*h))
                    .min_by_key(|(_, row)| row.seq)
                    .map(|(h, _)| *h)
            };
            let Some(victim) = oldest(false).or_else(|| oldest(true)) else {
                break;
            };
            rows.by_hash.remove(&victim);
        }
        let seq = rows.next_seq;
        rows.next_seq = seq.saturating_add(1);
        rows.by_hash.insert(hash, HeldRow { block, seq, waive });
    }

    pub fn remove(&self, hashes: &[BlockHash]) {
        let mut rows = self.0.write().unwrap();
        for hash in hashes {
            rows.by_hash.remove(hash);
        }
    }
}
