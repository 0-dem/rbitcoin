//! One resumable pass from a create-only scripthash index to history lists.
//!
//! Keys already on a `ver=3` page are finished and skipped. The scan is the
//! transaction outputs and their spend slots, not one walk per key.

use std::collections::{BTreeMap, HashMap, HashSet};

use rbitcoin_primitives::Fk;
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
    pub fn index_sh_spends(&self) -> Result<(), QueryError> {
        // Connect appends under this same lock. Holding it keeps a block that
        // lands during the scan on the history path after install.
        let _appender = self.sh.appender.lock().unwrap();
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
            let mut prefix = [0u8; 16];
            prefix.copy_from_slice(&key[..16]);
            candidates.insert(prefix, key);
        }
        if already {
            self.store.scripthash.note_history_live();
        }
        if candidates.is_empty() {
            if already {
                self.store.publish_sh_history_schema()?;
            }
            return Ok(());
        }
        let mut accs: HashMap<[u8; 16], Acc> = HashMap::new();
        let genesis = self.genesis_coinbase_fk()?;
        let n = self.store.txs.count();
        for i in 1..=n {
            let fk = Fk(i);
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
                    if Some(spender) == genesis {
                        continue;
                    }
                    acc.note_spend(spender, out.value)?;
                }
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
        Ok(())
    }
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
