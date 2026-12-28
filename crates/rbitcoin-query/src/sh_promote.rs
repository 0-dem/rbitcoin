//! One resumable pass from a create-only scripthash index to history lists.
//!
//! Keys already on a `ver=3` page are finished and skipped. The scan is the
//! transaction outputs and their spend slots, not one walk per key.

use std::collections::{BTreeMap, HashMap, HashSet};

use rbitcoin_primitives::{Fk, Height};
use rbitcoin_store::scripthash::PackedExtent;
use rbitcoin_store::scripthash_pages::ShHistoryStats;
use rbitcoin_store::scripthash_slabs::SH_MEGAKEY_MIN_FKS;
use rbitcoin_store::{script_hash, Store, StoreError};

use crate::scripthash::electrs_skips_script;
use crate::{Query, QueryError};

#[derive(Default)]
struct Acc {
    /// Paying transactions are `true`. A spend-only row is `false`.
    rows: BTreeMap<u64, bool>,
    funded_n: u32,
    funded_sum: i64,
    spent_n: u32,
    spent_sum: i64,
}

impl Acc {
    fn note_fund(&mut self, fk: Fk, value: u64) -> Result<(), StoreError> {
        self.rows.insert(fk.0, true);
        self.funded_n = self
            .funded_n
            .checked_add(1)
            .ok_or(StoreError::Corrupt("scripthash history stat overflow"))?;
        let value =
            i64::try_from(value).map_err(|_| StoreError::Corrupt("output value too large"))?;
        self.funded_sum = self
            .funded_sum
            .checked_add(value)
            .ok_or(StoreError::Corrupt("scripthash history stat overflow"))?;
        Ok(())
    }

    fn note_spend(&mut self, fk: Fk, value: u64) -> Result<(), StoreError> {
        self.rows.entry(fk.0).or_insert(false);
        self.spent_n = self
            .spent_n
            .checked_add(1)
            .ok_or(StoreError::Corrupt("scripthash history stat overflow"))?;
        let value =
            i64::try_from(value).map_err(|_| StoreError::Corrupt("output value too large"))?;
        self.spent_sum = self
            .spent_sum
            .checked_add(value)
            .ok_or(StoreError::Corrupt("scripthash history stat overflow"))?;
        Ok(())
    }
}

impl Query {
    /// Promote create-only keys at the extent floor to a history list.
    ///
    /// A second call skips a key whose last page is already `ver=3`. The
    /// genesis coinbase and an electrs-skipped script stay out of the list
    /// and the header. The first history page advances store meta to
    /// [`rbitcoin_primitives::SCHEMA_SH_HISTORY`].
    ///
    /// The chain scan does not hold the scripthash appender. The lock is taken
    /// again to catch up a block that landed during the scan and to install.
    /// A deep reorg of the pinned block rescans under that lock.
    pub fn index_sh_spends(&self) -> Result<(), QueryError> {
        let mut keys = Vec::new();
        self.store.scripthash.for_each_head(|key, _val| {
            keys.push(*key);
            Ok(())
        })?;
        let mut packed = Vec::new();
        self.store.scripthash.for_each_packed_extent(|ext| {
            packed.push(ext);
            Ok(())
        })?;
        let mut seen = HashSet::new();
        keys.retain(|key| seen.insert(*key));
        let mut already = false;
        let mut candidates: HashMap<[u8; 16], [u8; 32]> = HashMap::new();
        for key in keys {
            if self.store.scripthash.history_stats(&key)?.is_some() {
                already = true;
                continue;
            }
            if self.store.scripthash.create_count(&key)? < SH_MEGAKEY_MIN_FKS {
                continue;
            }
            if electrs_key(&self.store, &key)? {
                continue;
            }
            let mut prefix = [0u8; 16];
            prefix.copy_from_slice(&key[..16]);
            candidates.insert(prefix, key);
        }
        for ext in packed {
            if ext.history {
                already = true;
                continue;
            }
            let Some(key) = packed_key(&self.store, &ext)? else {
                continue;
            };
            if electrs_key(&self.store, &key)? {
                continue;
            }
            // Byte 20 can be unstamped. `create_count` recounts that page.
            if self.store.scripthash.create_count(&key)? < SH_MEGAKEY_MIN_FKS {
                continue;
            }
            let mut prefix = [0u8; 16];
            prefix.copy_from_slice(&key[..16]);
            candidates.insert(prefix, key);
        }
        if candidates.is_empty() {
            if already {
                let _appender = self.sh.appender.lock().unwrap();
                self.store.scripthash.note_history_live();
                self.store.publish_sh_history_schema()?;
            }
            return Ok(());
        }
        // Existing ver=3 keys must stay on the history path while this pass
        // runs. The long scan does not hold the appender: connect and
        // disconnect take that lock.
        if already {
            let _appender = self.sh.appender.lock().unwrap();
            self.store.scripthash.note_history_live();
        }
        let mut accs: HashMap<[u8; 16], Acc> = HashMap::new();
        // Pin the indexed chain, scan it without the appender, then catch up
        // under the lock. A candidate that write-behind plain-appended during
        // the scan is replaced by this install, so the suffix has to include
        // those blocks. A reorg of the pinned block discards the scan.
        let pin = self.history_anchor()?;
        let last = pin.as_ref().map(|pin| pin.last).unwrap_or(0);
        self.scan_history_accs(&candidates, &mut accs, 1, last)?;
        let _appender = self.sh.appender.lock().unwrap();
        let now = self.history_anchor()?;
        if !history_anchor_holds(&self.store, pin.as_ref(), now.as_ref())? {
            accs.clear();
            let end = now.as_ref().map(|pin| pin.last).unwrap_or(0);
            self.scan_history_accs(&candidates, &mut accs, 1, end)?;
        } else {
            let end = now.as_ref().map(|pin| pin.last).unwrap_or(0);
            if end > last {
                self.scan_history_accs(&candidates, &mut accs, last.saturating_add(1), end)?;
            }
        }
        let mut published = false;
        for (prefix, acc) in accs {
            if acc.rows.len() < SH_MEGAKEY_MIN_FKS as usize {
                continue;
            }
            let Some(key) = candidates.get(&prefix) else {
                continue;
            };
            let fks: Vec<Fk> = acc.rows.keys().copied().map(Fk).collect();
            let creates = acc.rows.values().filter(|pays| **pays).count() as u32;
            let stats = ShHistoryStats {
                tx_count: fks.len() as u32,
                funded_txo_count: acc.funded_n,
                funded_txo_sum: acc.funded_sum,
                spent_txo_count: acc.spent_n,
                spent_txo_sum: acc.spent_sum,
            };
            self.store
                .scripthash
                .install_history(key, &fks, creates, &stats)?;
            if !published {
                self.store.publish_sh_history_schema()?;
                published = true;
            }
        }
        // A ver=3 key was already on disk, and this pass installed nobody
        // (every candidate stayed under the row floor). Meta still has to move.
        if already && !published {
            self.store.publish_sh_history_schema()?;
        }
        Ok(())
    }

    /// Indexed height, its header, and the last tx fk of that block.
    fn history_anchor(&self) -> Result<Option<HistoryAnchor>, QueryError> {
        let Some(height) = self.sh_indexed_through_height() else {
            return Ok(None);
        };
        let Some(header_fk) = self.store.confirmed.get(Height(height))? else {
            return Err(StoreError::Corrupt(
                "scripthash history upgrade height has no header",
            ));
        };
        let Some((first, n)) = self.store.header_txs.get_range(header_fk)? else {
            return Err(StoreError::Corrupt(
                "scripthash history upgrade height has no txs",
            ));
        };
        if n == 0 {
            return Ok(None);
        }
        Ok(Some(HistoryAnchor {
            height,
            header_fk,
            last: first.0.saturating_add(u64::from(n - 1)),
        }))
    }

    /// Outputs and spends of candidate keys for create fks `from..=last`.
    ///
    /// A spender past `last` is a later block. It may already be
    /// confirmed-strong while its scripthash job is still queued. Recording
    /// it here makes the later append overlap this list.
    fn scan_history_accs(
        &self,
        candidates: &HashMap<[u8; 16], [u8; 32]>,
        accs: &mut HashMap<[u8; 16], Acc>,
        from: u64,
        last: u64,
    ) -> Result<(), QueryError> {
        if from == 0 || from > last {
            return Ok(());
        }
        let genesis = self.genesis_coinbase_fk()?;
        for i in from..=last {
            let fk = Fk(i);
            if !self.store.is_confirmed_strong(fk)? {
                continue;
            }
            let (_tx, outs) = self.store.get_tx_meta_and_outputs(fk)?;
            let is_genesis = Some(fk) == genesis;
            for (vout, out) in outs.iter().enumerate() {
                if electrs_skips_script(&out.script) {
                    continue;
                }
                let hash = script_hash(&out.script);
                let mut prefix = [0u8; 16];
                prefix.copy_from_slice(&hash[..16]);
                if !candidates.contains_key(&prefix) {
                    continue;
                }
                let acc = accs.entry(prefix).or_default();
                if !is_genesis {
                    acc.note_fund(fk, out.value)?;
                }
                for spender in self.store.spenders_create(fk, vout as u32)? {
                    if Some(spender) == genesis
                        || spender.0 > last
                        || !self.store.is_confirmed_strong(spender)?
                    {
                        continue;
                    }
                    acc.note_spend(spender, out.value)?;
                }
            }
        }
        Ok(())
    }
}

struct HistoryAnchor {
    height: u32,
    header_fk: Fk,
    last: u64,
}

/// The unlocked scan is still the indexed chain when `pinned` is absent, or
/// when that height is still confirmed under the same header and the chain
/// has not rewound past it.
fn history_anchor_holds(
    store: &Store,
    pinned: Option<&HistoryAnchor>,
    now: Option<&HistoryAnchor>,
) -> Result<bool, StoreError> {
    let Some(pinned) = pinned else {
        return Ok(true);
    };
    let Some(now) = now else {
        return Ok(false);
    };
    if now.height < pinned.height {
        return Ok(false);
    }
    Ok(store.confirmed.get(Height(pinned.height))? == Some(pinned.header_fk))
}

/// Script hash of the output that owns this packed extent, when it is readable.
fn packed_key(store: &Store, ext: &PackedExtent) -> Result<Option<[u8; 32]>, StoreError> {
    let (_tx, outs) = store.get_tx_meta_and_outputs(ext.last_fk)?;
    for out in &outs {
        if electrs_skips_script(&out.script) {
            continue;
        }
        let hash = script_hash(&out.script);
        if store.scripthash.same_packed_extent(&hash, ext)? {
            return Ok(Some(hash));
        }
    }
    Ok(None)
}

/// True when the key's script is one electrs does not index, or the script
/// cannot be read. Either way the key stays create-only.
fn electrs_key(store: &Store, key: &[u8; 32]) -> Result<bool, StoreError> {
    let Some(fk) = store.scripthash.last_create_fk(key)? else {
        return Ok(true);
    };
    let (_tx, outs) = store.get_tx_meta_and_outputs(fk)?;
    let Some(script) = outs.iter().find_map(|out| {
        let hash = script_hash(&out.script);
        (hash[..16] == key[..16]).then_some(out.script.as_slice())
    }) else {
        return Ok(true);
    };
    Ok(electrs_skips_script(script))
}
