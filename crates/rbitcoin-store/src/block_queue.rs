//! In-RAM block payload queue for the combined archive/confirm path.
//!
//! **Why RAM (not disk):** peer wire would otherwise be written once to a durable
//! queue and again into Class A on confirm — **double disk write per block**.
//! Keeping the same FIFO / height-index structure in process memory trades
//! **redownload on restart** and peak RAM for a single durable write (Class A).
//!
//! **Lifecycle:** enqueue after peer framing (raw payload + stamped Σ inputs;
//! no full block parse); lookup **takes** raw on emit (`take_raw`);
//! **dequeue only after combined confirm-write** (or permanent reject).
//! Restart does **not** rehydrate payloads (queue starts empty).
//!
//! **Primary capacity** is soft densify assign in the net layer (no hysteresis):
//! under ~100 MiB free densify ahead; over ~100 MiB only the next ~1 min of
//! confirm work at tip rate; at/over the 1 GiB assign-stop (`RBITCOIN_BLOCK_QUEUE_GB`
//! / `RBITCOIN_BLOCK_QUEUE_BYTES`) densify holes only within that ~1 min window **and** not past
//! fetched_hi (do not grow past fetched; do not densify far holes outside the
//! window). This type **always** accepts already-requested payloads (OOM aside).

use crate::error::StoreError;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Raw row removed by [`BlockQueue::take_raw`] (lookup consume).
#[derive(Debug, Clone)]
pub struct TakenRaw {
    pub hash: [u8; 32],
    pub header_fk: u64,
    pub payload: Vec<u8>,
}

/// One queued block. `payload` is empty after [`BlockQueue::promote_wave`].
#[derive(Debug, Clone)]
pub struct QueuedBlock {
    pub id: u64,
    pub height: u32,
    pub hash: [u8; 32],
    pub header_fk: u64,
    pub payload: Vec<u8>,
}

/// Wire bytes or a post-lookup charge (decoded `Block` lives on Query).
#[derive(Debug, Clone)]
#[doc(hidden)]
pub enum QueuedBody {
    /// `Vec` inside the `Arc` so [`BlockQueue::take_raw`] can unwrap the
    /// allocation when lookup holds the last handle. `Arc<[u8]>` cannot
    /// `try_unwrap` (the slice is unsized).
    Raw(Arc<Vec<u8>>),
    Promoted {
        charge: u64,
    },
}

impl QueuedBody {
    #[doc(hidden)]
    pub fn charge(&self) -> u64 {
        match self {
            Self::Raw(v) => v.len() as u64,
            Self::Promoted { charge } => *charge,
        }
    }

    #[doc(hidden)]
    pub fn payload(&self) -> &[u8] {
        match self {
            Self::Raw(v) => v.as_slice(),
            Self::Promoted { .. } => &[],
        }
    }
}

/// Index-only view of a queue entry (no payload clone).
#[derive(Debug, Clone, Copy)]
pub struct QueuedBlockMeta {
    pub id: u64,
    pub height: u32,
    pub hash: [u8; 32],
    pub header_fk: u64,
    /// Raw wire length, or decoded charge after promote.
    pub payload_len: u64,
    /// Σ `tx.input` from [`crate::block_wire_input_count`] at enqueue (`0` if unreadable).
    pub n_inputs: u32,
    /// Lookup finished TipOnly for this height (load may still leftover-stamp).
    pub resolve_complete: bool,
}

/// Values from the lowest key held to the highest, one slot per key, so a
/// lookup is one index. Both end slots are always filled.
#[derive(Debug)]
pub struct Window<T> {
    base: u64,
    slots: VecDeque<Option<T>>,
    live: usize,
}

impl<T> Window<T> {
    fn new() -> Self {
        Self {
            base: 0,
            slots: VecDeque::new(),
            live: 0,
        }
    }

    /// Slots held, counting the empty ones between two keys.
    pub fn span(&self) -> usize {
        self.slots.len()
    }

    fn len(&self) -> usize {
        self.live
    }

    fn lowest(&self) -> Option<u64> {
        self.slots.front().map(|_| self.base)
    }

    fn highest(&self) -> Option<u64> {
        let last = self.slots.len().checked_sub(1)?;
        Some(self.base + last as u64)
    }

    fn index_of(&self, key: u64) -> Option<usize> {
        usize::try_from(key.checked_sub(self.base)?).ok()
    }

    fn get(&self, key: u64) -> Option<&T> {
        self.slots.get(self.index_of(key)?)?.as_ref()
    }

    fn get_mut(&mut self, key: u64) -> Option<&mut T> {
        let i = self.index_of(key)?;
        self.slots.get_mut(i)?.as_mut()
    }

    fn insert(&mut self, key: u64, value: T) {
        if self.slots.is_empty() {
            self.base = key;
        }
        for _ in key..self.base {
            self.slots.push_front(None);
        }
        self.base = self.base.min(key);
        let i = (key - self.base) as usize;
        let len = self.slots.len().max(i + 1);
        self.slots.resize_with(len, || None);
        if self.slots[i].replace(value).is_none() {
            self.live += 1;
        }
    }

    fn remove(&mut self, key: u64) -> Option<T> {
        let i = self.index_of(key)?;
        let value = self.slots.get_mut(i)?.take()?;
        self.live -= 1;
        while let Some(None) = self.slots.front() {
            self.slots.pop_front();
            self.base += 1;
        }
        while let Some(None) = self.slots.back() {
            self.slots.pop_back();
        }
        // A drained queue gives its memory back.
        if self.slots.is_empty() {
            self.slots = VecDeque::new();
        }
        Some(value)
    }

    fn iter(&self) -> impl Iterator<Item = (u64, &T)> {
        self.range(0, u64::MAX)
    }

    /// Held keys in `lo..=hi`, ascending.
    fn range(&self, lo: u64, hi: u64) -> impl Iterator<Item = (u64, &T)> {
        let from = lo.max(self.base);
        (from..=hi)
            .zip(self.slots.iter().skip((from - self.base) as usize))
            .filter_map(|(key, slot)| Some((key, slot.as_ref()?)))
    }
}

/// Height → queue id. The unknown height, `u32::MAX`, has its own field:
/// a slot for it would stretch the window over every height below it.
#[derive(Debug)]
pub struct HeightWindow {
    known: Window<u64>,
    unknown: Option<u64>,
}

impl HeightWindow {
    fn new() -> Self {
        Self {
            known: Window::new(),
            unknown: None,
        }
    }

    /// Slots in the height window. The unknown-height row is not one of them.
    pub fn span(&self) -> usize {
        self.known.span()
    }

    /// Lowest height still queued.
    pub fn lowest(&self) -> Option<u32> {
        let known = self.known.lowest().map(|h| h as u32);
        known.or(self.unknown.map(|_| u32::MAX))
    }

    /// Highest height still queued.
    pub fn highest(&self) -> Option<u32> {
        let unknown = self.unknown.map(|_| u32::MAX);
        unknown.or(self.known.highest().map(|h| h as u32))
    }

    pub fn get(&self, height: u32) -> Option<u64> {
        if height == u32::MAX {
            return self.unknown;
        }
        self.known.get(u64::from(height)).copied()
    }

    pub fn contains(&self, height: u32) -> bool {
        self.get(height).is_some()
    }

    pub fn insert(&mut self, height: u32, id: u64) {
        if height == u32::MAX {
            self.unknown = Some(id);
        } else {
            self.known.insert(u64::from(height), id);
        }
    }

    pub fn remove(&mut self, height: u32) -> Option<u64> {
        if height == u32::MAX {
            return self.unknown.take();
        }
        self.known.remove(u64::from(height))
    }

    /// Occupied ids whose height is in `lo..=hi`. The unknown-height row is
    /// included only when the span includes `u32::MAX`.
    fn ids_in_span(&self, lo: u32, hi: u32) -> impl Iterator<Item = (u32, u64)> + '_ {
        let unknown = self.unknown.filter(|_| hi == u32::MAX);
        self.known
            .range(u64::from(lo), u64::from(hi))
            .map(|(h, &id)| (h as u32, id))
            .chain(unknown.map(|id| (u32::MAX, id)))
    }

    fn heights(&self) -> impl Iterator<Item = u32> + '_ {
        self.ids_in_span(0, u32::MAX).map(|(h, _)| h)
    }
}

/// Heights still queued for one hash. One height stays inline.
#[derive(Clone, Debug)]
pub enum QueuedHeights {
    One(u32),
    Many(Vec<u32>),
}

impl QueuedHeights {
    pub fn is_inline(&self) -> bool {
        matches!(self, Self::One(_))
    }

    fn contains(&self, height: u32) -> bool {
        match self {
            Self::One(h) => *h == height,
            Self::Many(heights) => heights.contains(&height),
        }
    }

    fn push_new(&mut self, height: u32) {
        if self.contains(height) {
            return;
        }
        match self {
            Self::One(h) => *self = Self::Many(vec![*h, height]),
            Self::Many(heights) => heights.push(height),
        }
    }

    fn without(self, height: u32) -> Option<Self> {
        match self {
            Self::One(h) if h == height => None,
            Self::One(h) => Some(Self::One(h)),
            Self::Many(heights) => {
                let heights: Vec<u32> = heights.into_iter().filter(|h| *h != height).collect();
                match heights.len() {
                    0 => None,
                    1 => Some(Self::One(heights[0])),
                    _ => Some(Self::Many(heights)),
                }
            }
        }
    }

    fn to_vec(&self) -> Vec<u32> {
        match self {
            Self::One(h) => vec![*h],
            Self::Many(heights) => heights.clone(),
        }
    }
}

/// Process-local FIFO of block payloads (append + delete-by-id).
///
/// Never writes rec files. `store_dir` is accepted only to remove a legacy
/// `block_queue/` dir.
pub struct BlockQueue {
    pub next_id: AtomicU64,
    /// id → entry. Ids come from `fetch_add(1)`, so the live ones are a window
    /// from the oldest.
    pub index: Window<IndexEntry>,
    /// First-wins height → id. A window from the lowest queued height.
    /// Height APIs must not walk `index`.
    pub height_to_id: HeightWindow,
    /// Hash → heights that still hold that hash. One height stays inline.
    /// `has_hash` is one map lookup.
    pub by_hash: HashMap<[u8; 32], QueuedHeights>,
    pub bytes: u64,
    /// Rows whose body is `Promoted`. Updated when a row is promoted or
    /// removed, so a sizes snapshot does not walk `index`.
    promoted: usize,
}

#[derive(Debug, Clone)]
#[doc(hidden)]
pub struct IndexEntry {
    pub height: u32,
    pub hash: [u8; 32],
    pub header_fk: u64,
    pub body: QueuedBody,
    pub n_inputs: u32,
    pub resolve_complete: bool,
    /// Caller's id for the peer that sent this wire (opaque here; RAM only).
    pub sender: Option<u64>,
}

impl BlockQueue {
    /// Create an empty in-RAM queue. Legacy on-disk `store_dir/block_queue/` is
    /// not loaded (redownload after restart); best-effort remove stale files.
    pub fn open_or_create(store_dir: &Path) -> Result<Self, StoreError> {
        let legacy = store_dir.join("block_queue");
        if legacy.exists() {
            let _ = std::fs::remove_dir_all(&legacy);
        }
        Ok(Self::empty())
    }

    /// Empty queue with no legacy-directory cleanup.
    pub fn empty() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            index: Window::new(),
            height_to_id: HeightWindow::new(),
            by_hash: HashMap::new(),
            bytes: 0,
            promoted: 0,
        }
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn count(&self) -> usize {
        self.index.len()
    }

    /// Append a block payload in RAM. Returns queue id.
    ///
    /// Always accepts (IBD densify assign-stop is request-limited; never refuse
    /// already-requested bodies here).
    pub fn enqueue(
        &mut self,
        height: u32,
        hash: [u8; 32],
        header_fk: u64,
        payload: &[u8],
    ) -> Result<u64, StoreError> {
        let n_inputs = crate::block_wire_input_count(payload).unwrap_or(0);
        self.enqueue_vec(height, hash, header_fk, payload.to_vec(), n_inputs, None)
    }

    /// Enqueue an already-owned payload (copy happened outside the BQ lock).
    ///
    /// `n_inputs` is [`crate::block_wire_input_count`] from the caller so the
    /// walk can run off the BQ mutex (peer offer). `sender` is the caller's id
    /// for the peer the wire came from, if any.
    pub fn enqueue_vec(
        &mut self,
        height: u32,
        hash: [u8; 32],
        header_fk: u64,
        payload: Vec<u8>,
        n_inputs: u32,
        sender: Option<u64>,
    ) -> Result<u64, StoreError> {
        if let Some(id) = self.height_to_id.get(height) {
            return Ok(id);
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.bytes = self.bytes.saturating_add(payload.len() as u64);
        self.index.insert(
            id,
            IndexEntry {
                height,
                hash,
                header_fk,
                body: QueuedBody::Raw(Arc::new(payload)),
                n_inputs,
                resolve_complete: false,
                sender,
            },
        );
        self.height_to_id.insert(height, id);
        self.remember_hash(hash, height);
        Ok(id)
    }

    #[doc(hidden)]
    pub fn remember_hash(&mut self, hash: [u8; 32], height: u32) {
        match self.by_hash.entry(hash) {
            Entry::Occupied(mut slot) => slot.get_mut().push_new(height),
            Entry::Vacant(slot) => {
                slot.insert(QueuedHeights::One(height));
            }
        }
    }

    #[doc(hidden)]
    pub fn forget_hash(&mut self, hash: &[u8; 32], height: u32) {
        let Some(heights) = self.by_hash.remove(hash) else {
            return;
        };
        if let Some(heights) = heights.without(height) {
            self.by_hash.insert(*hash, heights);
        }
    }

    /// True if any row still carries `hash`. One map lookup, no row scan.
    pub fn has_hash(&self, hash: &[u8; 32]) -> bool {
        self.by_hash.contains_key(hash)
    }

    /// Heights whose row hash is `hash` (first-wins order).
    pub fn heights_for_hash(&self, hash: &[u8; 32]) -> Vec<u32> {
        self.by_hash
            .get(hash)
            .map(QueuedHeights::to_vec)
            .unwrap_or_default()
    }

    /// Load payload by id.
    pub fn get(&self, id: u64) -> Result<Option<QueuedBlock>, StoreError> {
        let Some(e) = self.index.get(id) else {
            return Ok(None);
        };
        Ok(Some(QueuedBlock {
            id,
            height: e.height,
            hash: e.hash,
            header_fk: e.header_fk,
            payload: e.body.payload().to_vec(),
        }))
    }

    /// List all ids ascending.
    pub fn ids(&self) -> Vec<u64> {
        self.index.iter().map(|(id, _)| id).collect()
    }

    /// Remove after confirm-write / permanent reject.
    pub fn dequeue(&mut self, id: u64) -> Result<bool, StoreError> {
        let Some(e) = self.index.remove(id) else {
            return Ok(false);
        };
        self.bytes = self.bytes.saturating_sub(e.body.charge());
        if matches!(e.body, QueuedBody::Promoted { .. }) {
            self.promoted = self.promoted.saturating_sub(1);
        }
        if self.height_to_id.get(e.height) == Some(id) {
            self.height_to_id.remove(e.height);
        }
        self.forget_hash(&e.hash, e.height);
        Ok(true)
    }

    /// Take raw payload and remove the row. `None` if missing or already promoted.
    pub fn take_raw(&mut self, height: u32) -> Option<TakenRaw> {
        let id = self.height_to_id.get(height)?;
        let e = self.index.get_mut(id)?;
        let payload = match &mut e.body {
            QueuedBody::Raw(v) => {
                let arc = std::mem::replace(v, Arc::new(Vec::new()));
                Arc::try_unwrap(arc).unwrap_or_else(|shared| (*shared).clone())
            }
            QueuedBody::Promoted { .. } => return None,
        };
        let e = self.index.get(id)?;
        let out = TakenRaw {
            hash: e.hash,
            header_fk: e.header_fk,
            payload,
        };
        self.bytes = self.bytes.saturating_sub(out.payload.len() as u64);
        let _ = self.dequeue(id);
        Some(out)
    }

    /// Dequeue the row at `height` (0 or 1; a second body at the same height is not stored).
    pub fn dequeue_height(&mut self, height: u32) -> Result<usize, StoreError> {
        let Some(id) = self.height_to_id.get(height) else {
            return Ok(0);
        };
        Ok(usize::from(self.dequeue(id)?))
    }

    /// Drop every queued height above `keep`, including the unknown height.
    /// One walk of the window, then one removal per dropped height.
    pub fn dequeue_above(&mut self, keep: u32) -> Result<usize, StoreError> {
        let drop_these: Vec<u32> = self.height_to_id.heights().filter(|&h| h > keep).collect();
        let mut n = 0;
        for height in drop_these {
            n += self.dequeue_height(height)?;
        }
        Ok(n)
    }

    /// Contiguous unresolved heights from `path_lo`. Stops at the first height
    /// not on the queue (a hole). Skips resolve-complete and `skip` without
    /// treating those as a gap. Capped at `cap`.
    ///
    /// When `lens` is set, it receives each returned height's wire charge
    /// during this walk. Callers must not lock the queue again per height.
    pub fn unresolved_heights(
        &self,
        path_lo: u32,
        skip: &HashSet<u32>,
        cap: usize,
        mut lens: Option<&mut Vec<u64>>,
    ) -> Vec<u32> {
        if let Some(slot) = lens.as_mut() {
            slot.clear();
        }
        if cap == 0 {
            return Vec::new();
        }
        let mut out: Vec<u32> = Vec::new();
        let mut h = path_lo;
        while out.len() < cap {
            if !self.contains_height(h) {
                break;
            }
            if !self.is_resolve_complete(h) && !skip.contains(&h) {
                if let Some(slot) = lens.as_mut() {
                    let Some(wire) = self
                        .height_to_id
                        .get(h)
                        .and_then(|id| self.index.get(id))
                        .map(|e| e.body.charge())
                    else {
                        break;
                    };
                    slot.push(wire);
                }
                out.push(h);
            }
            h = match h.checked_add(1) {
                Some(n) => n,
                None => break,
            };
        }
        out
    }

    /// Index-only listing (ascending id).
    pub fn list_meta(&self) -> Vec<QueuedBlockMeta> {
        self.index
            .iter()
            .map(|(id, e)| QueuedBlockMeta {
                id,
                height: e.height,
                hash: e.hash,
                header_fk: e.header_fk,
                payload_len: e.body.charge(),
                n_inputs: e.n_inputs,
                resolve_complete: e.resolve_complete,
            })
            .collect()
    }

    /// How many rows `keep` accepts. `keep` sees the height and whether
    /// lookup finished. It must not take this queue's lock again.
    pub fn count_rows(&self, mut keep: impl FnMut(u32, bool) -> bool) -> usize {
        self.index
            .iter()
            .filter(|(_, e)| keep(e.height, e.resolve_complete))
            .count()
    }

    /// Load payload for a height (confirm load intake). First match by height.
    ///
    /// Does **not** dequeue — confirm-write / permanent reject removes the rec.
    pub fn get_by_height(&self, height: u32) -> Result<Option<QueuedBlock>, StoreError> {
        let Some(id) = self.height_to_id.get(height) else {
            return Ok(None);
        };
        self.get(id)
    }

    /// True if any rec exists for `height`.
    pub fn contains_height(&self, height: u32) -> bool {
        self.height_to_id.contains(height)
    }

    /// Heights currently on the queue (ascending).
    pub fn heights(&self) -> Vec<u32> {
        self.height_to_id.heights().collect()
    }

    /// Highest height among recs (`None` if empty).
    pub fn max_height(&self) -> Option<u32> {
        self.height_to_id.highest()
    }

    /// Lowest height among recs (`None` if empty).
    pub fn min_height(&self) -> Option<u32> {
        self.height_to_id.lowest()
    }

    /// First queue id for `height`, if any.
    pub fn id_for_height(&self, height: u32) -> Option<u64> {
        self.height_to_id.get(height)
    }

    #[doc(hidden)]
    pub fn entry_for_height(&self, height: u32) -> Option<&IndexEntry> {
        self.height_to_id
            .get(height)
            .and_then(|id| self.index.get(id))
    }

    #[doc(hidden)]
    pub fn entry_mut_for_height(&mut self, height: u32) -> Result<&mut IndexEntry, StoreError> {
        let id = self.height_to_id.get(height).ok_or(StoreError::NotFound)?;
        self.index.get_mut(id).ok_or(StoreError::NotFound)
    }

    /// Lookup finished this height: every external parent has a hit (or none exist).
    pub fn mark_resolve_complete(&mut self, height: u32) -> Result<(), StoreError> {
        self.entry_mut_for_height(height)?.resolve_complete = true;
        Ok(())
    }

    pub fn is_resolve_complete(&self, height: u32) -> bool {
        self.entry_for_height(height)
            .map(|e| e.resolve_complete)
            .unwrap_or(false)
    }

    /// Hash of the first queue entry at `height`, if any (no payload clone).
    pub fn hash_at_height(&self, height: u32) -> Option<[u8; 32]> {
        self.entry_for_height(height).map(|e| e.hash)
    }

    /// Hashes queued in `lo..=hi`, in height order. Empty heights are omitted.
    pub fn hashes_in_span(&self, lo: u32, hi: u32) -> Vec<(u32, [u8; 32])> {
        self.height_to_id
            .ids_in_span(lo, hi)
            .filter_map(|(height, id)| self.index.get(id).map(|e| (height, e.hash)))
            .collect()
    }

    /// Enqueue-stamped Σ inputs (`None` if height missing).
    pub fn input_count_at(&self, height: u32) -> Option<u32> {
        self.entry_for_height(height).map(|e| e.n_inputs)
    }

    /// Class A header fk stamped at enqueue (`None` if height missing).
    pub fn header_fk_at(&self, height: u32) -> Option<u64> {
        self.entry_for_height(height).map(|e| e.header_fk)
    }

    /// Sender id given at enqueue (`None` if height missing or none given).
    pub fn sender_at(&self, height: u32) -> Option<u64> {
        self.entry_for_height(height).and_then(|e| e.sender)
    }

    /// One-pass height list for a load pack: stored hash + resolve-complete.
    /// Missing heights are omitted (caller treats as body-missing).
    pub fn pack_snapshot(&self, heights: &[u32]) -> Vec<(u32, [u8; 32], bool)> {
        let mut out = Vec::with_capacity(heights.len());
        for &h in heights {
            if let Some(e) = self.entry_for_height(h) {
                out.push((h, e.hash, e.resolve_complete));
            }
        }
        out
    }

    /// True when `height` still holds a raw (unpromoted) payload. No clone.
    pub fn has_raw(&self, height: u32) -> bool {
        matches!(
            self.entry_for_height(height).map(|e| &e.body),
            Some(QueuedBody::Raw(_))
        )
    }

    /// Another handle on the still-raw frame. Promoted / missing → `None`.
    ///
    /// Clones the `Arc`, not the bytes.
    pub fn raw_payload(&self, height: u32) -> Option<Arc<Vec<u8>>> {
        match self.entry_for_height(height).map(|e| &e.body) {
            Some(QueuedBody::Raw(v)) => Some(Arc::clone(v)),
            _ => None,
        }
    }

    /// Raw wire for `heights` still holding payload. One pass; skips promoted.
    ///
    /// Lookup wave must not use this for the unresolved cap — clone via
    /// [`Self::raw_payload`] per height that will actually decode.
    pub fn raw_payloads(&self, heights: &[u32]) -> Vec<(u32, Vec<u8>)> {
        let want: HashSet<u32> = heights.iter().copied().collect();
        let mut out = Vec::new();
        for (_, e) in self.index.iter() {
            if !want.contains(&e.height) {
                continue;
            }
            if let QueuedBody::Raw(v) = &e.body {
                out.push((e.height, v.as_slice().to_vec()));
            }
        }
        out
    }

    /// Replace raw with a decoded charge for each height. Returns how many
    /// were still raw. Already-promoted rows keep their charge. One pass.
    pub fn promote_wave(&mut self, items: &[(u32, u64)]) -> Result<usize, StoreError> {
        let mut n = 0usize;
        for &(height, charge) in items {
            let old = {
                let Ok(e) = self.entry_mut_for_height(height) else {
                    continue;
                };
                if matches!(e.body, QueuedBody::Promoted { .. }) {
                    continue;
                }
                let old = e.body.charge();
                e.body = QueuedBody::Promoted { charge };
                old
            };
            self.bytes = self.bytes.saturating_sub(old).saturating_add(charge);
            self.promoted = self.promoted.saturating_add(1);
            n += 1;
        }
        Ok(n)
    }

    pub fn promoted_count(&self) -> usize {
        self.promoted
    }
}
