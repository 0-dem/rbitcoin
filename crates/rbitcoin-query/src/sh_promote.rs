//! One resumable pass from a create-only scripthash index to history lists.
//!
//! Keys already on a `ver=3` page are finished and skipped. The scan is the
//! transaction outputs and their spend slots, not one walk per key.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use rbitcoin_primitives::{Fk, Height};
use rbitcoin_store::scripthash::{
    utxo_install_ckpt, utxo_track_keeps_pack, PackedExtent, ReservedUtxo, SH_UTXO_REORG_LAG,
};
use rbitcoin_store::scripthash_pages::ShHistoryStats;
use rbitcoin_store::scripthash_slabs::SH_MEGAKEY_MIN_FKS;
use rbitcoin_store::{script_hash, Store, StoreError};

use crate::scripthash::electrs_skips_script;
use crate::{Query, QueryError};

#[cfg(all(debug_assertions, feature = "testutil"))]
type HistoryScanHook = Box<dyn FnMut(u32)>;

#[cfg(all(debug_assertions, feature = "testutil"))]
thread_local! {
    static HISTORY_SCAN_HOOK: std::cell::RefCell<Option<HistoryScanHook>> =
        std::cell::RefCell::new(None);
}

/// Test stand-in for a reorg between two heights of the unlocked scan.
#[cfg(all(debug_assertions, feature = "testutil"))]
#[doc(hidden)]
pub fn set_history_scan_hook(hook: Option<HistoryScanHook>) {
    HISTORY_SCAN_HOOK.with(|slot| *slot.borrow_mut() = hook);
}

#[cfg(all(debug_assertions, feature = "testutil"))]
fn run_history_scan_hook(height: u32) {
    let hook = HISTORY_SCAN_HOOK.with(|slot| slot.borrow_mut().take());
    let Some(mut hook) = hook else {
        return;
    };
    hook(height);
    HISTORY_SCAN_HOOK.with(|slot| {
        if slot.borrow().is_none() {
            *slot.borrow_mut() = Some(hook);
        }
    });
}

#[cfg(all(debug_assertions, feature = "testutil"))]
type HistoryInstallHook = Box<dyn FnMut()>;

#[cfg(all(debug_assertions, feature = "testutil"))]
thread_local! {
    static HISTORY_INSTALL_HOOK: std::cell::RefCell<Option<HistoryInstallHook>> =
        std::cell::RefCell::new(None);
}

/// Test stand-in for a degrade or a wipe after this pass has decided a
/// ver=3 page exists and before it publishes meta 32.
#[cfg(all(debug_assertions, feature = "testutil"))]
#[doc(hidden)]
pub fn set_history_install_hook(hook: Option<HistoryInstallHook>) {
    HISTORY_INSTALL_HOOK.with(|slot| *slot.borrow_mut() = hook);
}

#[cfg(all(debug_assertions, feature = "testutil"))]
fn run_history_install_hook() {
    let hook = HISTORY_INSTALL_HOOK.with(|slot| slot.borrow_mut().take());
    let Some(mut hook) = hook else {
        return;
    };
    hook();
    HISTORY_INSTALL_HOOK.with(|slot| {
        if slot.borrow().is_none() {
            *slot.borrow_mut() = Some(hook);
        }
    });
}

#[cfg(all(debug_assertions, feature = "testutil"))]
type HistoryRowHook = Box<dyn FnMut()>;

#[cfg(all(debug_assertions, feature = "testutil"))]
thread_local! {
    static HISTORY_ROW_HOOK: std::cell::RefCell<Option<HistoryRowHook>> =
        std::cell::RefCell::new(None);
}

/// Test stand-in for shutdown between two history installs.
#[cfg(all(debug_assertions, feature = "testutil"))]
#[doc(hidden)]
pub fn set_history_row_hook(hook: Option<HistoryRowHook>) {
    HISTORY_ROW_HOOK.with(|slot| *slot.borrow_mut() = hook);
}

#[cfg(all(debug_assertions, feature = "testutil"))]
fn run_history_row_hook() {
    let hook = HISTORY_ROW_HOOK.with(|slot| slot.borrow_mut().take());
    let Some(mut hook) = hook else {
        return;
    };
    hook();
    HISTORY_ROW_HOOK.with(|slot| {
        if slot.borrow().is_none() {
            *slot.borrow_mut() = Some(hook);
        }
    });
}

#[cfg(all(debug_assertions, feature = "testutil"))]
use rbitcoin_store::{HeaderRecord, InputRecord, OutputRecord, TxRecord};

struct Row {
    pays: bool,
    height: u32,
    fund: u32,
    spend: u32,
}

#[derive(Default)]
struct Acc {
    /// One row per confirmed fk. Height and output counts live here so the
    /// pin, chosen after the scan, does not need a second map.
    rows: BTreeMap<u64, Row>,
    /// A later confirmed fk fell below an earlier one. The row map is sorted,
    /// so this is the only record of that inversion.
    disordered: bool,
    /// Highest fk noted for this key. `0` means none yet.
    chain_max: u64,
    /// Full script hash from an output. The head key is 16 bytes, so Class A
    /// cannot match `script_hash` against that padded key.
    script: Option<[u8; 32]>,
    funded_n: u32,
    funded_sum: i64,
    spent_n: u32,
    spent_sum: i64,
}

impl Acc {
    fn note_order(&mut self, fk: Fk) {
        if self.chain_max != 0 && fk.0 < self.chain_max {
            self.disordered = true;
        }
        if fk.0 > self.chain_max {
            self.chain_max = fk.0;
        }
    }

    fn remember_script(&mut self, hash: &[u8; 32]) {
        if self.script.is_none() {
            self.script = Some(*hash);
        }
    }

    fn note_fund(
        &mut self,
        fk: Fk,
        value: u64,
        height: u32,
        script: &[u8; 32],
    ) -> Result<(), StoreError> {
        self.remember_script(script);
        self.note_order(fk);
        let entry = self.rows.entry(fk.0).or_insert(Row {
            pays: false,
            height,
            fund: 0,
            spend: 0,
        });
        entry.pays = true;
        entry.height = height;
        entry.fund = entry
            .fund
            .checked_add(1)
            .ok_or(StoreError::Corrupt("scripthash history stat overflow"))?;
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

    fn note_spend(
        &mut self,
        fk: Fk,
        value: u64,
        height: u32,
        script: &[u8; 32],
    ) -> Result<(), StoreError> {
        self.remember_script(script);
        self.note_order(fk);
        let entry = self.rows.entry(fk.0).or_insert(Row {
            pays: false,
            height,
            fund: 0,
            spend: 0,
        });
        entry.height = height;
        entry.spend = entry
            .spend
            .checked_add(1)
            .ok_or(StoreError::Corrupt("scripthash history stat overflow"))?;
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

    /// Live outputs, history rows, and the highest fk at or below `pin`.
    fn at_pin(&self, pin: u32) -> (u32, u32, u64) {
        let mut funded = 0u32;
        let mut spent = 0u32;
        let mut rows = 0u32;
        let mut ckpt_fk = 0u64;
        for (fk, row) in &self.rows {
            if row.height > pin {
                continue;
            }
            rows = rows.saturating_add(1);
            funded = funded.saturating_add(row.fund);
            spent = spent.saturating_add(row.spend);
            ckpt_fk = *fk;
        }
        (funded.saturating_sub(spent), rows, ckpt_fk)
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
    /// The chain scan does not hold the scripthash appender. Each key takes
    /// the build owner, drops the appender for Class A and the pack payload,
    /// and publishes before the next key. A deep reorg rescans.
    pub fn index_sh_spends(&self) -> Result<(), QueryError> {
        self.index_sh_spends_until(&AtomicBool::new(false))
    }

    /// [`Self::index_sh_spends`], returning once `stop` is set. Keys already
    /// installed stay. The next start skips them and resumes the rest.
    #[doc(hidden)]
    pub fn index_sh_spends_until(&self, stop: &AtomicBool) -> Result<(), QueryError> {
        if self.sh_degraded() || stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut keys = Vec::new();
        // Inline and slab heads cannot hold a history page or 257 creates.
        if let Err(e) = self.store.scripthash.for_each_head(|key, val| {
            if stop.load(Ordering::Relaxed) {
                return Err(StoreError::Cancelled("scripthash history upgrade stopped"));
            }
            if val.is_paged() {
                keys.push(*key);
            }
            Ok(())
        }) {
            if matches!(e, StoreError::Cancelled(_)) {
                return Ok(());
            }
            return Err(e);
        }
        let mut packed = Vec::new();
        if let Err(e) = self.store.scripthash.for_each_packed_extent(|ext| {
            if stop.load(Ordering::Relaxed) {
                return Err(StoreError::Cancelled("scripthash history upgrade stopped"));
            }
            packed.push(ext);
            Ok(())
        }) {
            if matches!(e, StoreError::Cancelled(_)) {
                return Ok(());
            }
            return Err(e);
        }
        let keys = {
            let mut seen = HashSet::new();
            keys.retain(|key| seen.insert(*key));
            keys
        };
        let mut already = false;
        let mut witnessed: Vec<[u8; 32]> = Vec::new();
        let mut packed_hist: Vec<PackedExtent> = Vec::new();
        let mut candidates: HashMap<[u8; 16], [u8; 32]> = HashMap::new();
        for key in keys {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            if self
                .sh_read_latching(|| self.store.scripthash.history_stats(&key))?
                .is_some()
            {
                already = true;
                witnessed.push(key);
                continue;
            }
            if self.sh_read_latching(|| self.store.scripthash.create_count(&key))?
                < SH_MEGAKEY_MIN_FKS
            {
                continue;
            }
            if self.sh_read_latching(|| electrs_key(&self.store, &key))? {
                continue;
            }
            let mut prefix = [0u8; 16];
            prefix.copy_from_slice(&key[..16]);
            candidates.insert(prefix, key);
        }
        for ext in packed {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            if ext.history {
                already = true;
                // The newest row can be a spend. Its outputs do not pay this
                // script, so the key cannot be recovered from that tx.
                // The extent itself is the witness.
                packed_hist.push(ext);
                continue;
            }
            let Some(key) = self.sh_read_latching(|| packed_key(&self.store, &ext))? else {
                continue;
            };
            if self.sh_read_latching(|| electrs_key(&self.store, &key))? {
                continue;
            }
            // Byte 20 can be unstamped. `create_count` recounts that page.
            if self.sh_read_latching(|| self.store.scripthash.create_count(&key))?
                < SH_MEGAKEY_MIN_FKS
            {
                continue;
            }
            let mut prefix = [0u8; 16];
            prefix.copy_from_slice(&key[..16]);
            candidates.insert(prefix, key);
        }
        // Publish before the scan and before a missing-watermark return.
        // Those paths used to leave meta at 31 while a ver=3 page was live,
        // and the next block that touched it degraded the index.
        if already {
            self.publish_witnessed_history(stop, &witnessed, &packed_hist)?;
        }
        if candidates.is_empty() {
            return Ok(());
        }
        self.promote_candidates(&candidates, stop)
    }

    /// Scan through the watermark, then publish one key at a time.
    ///
    /// No watermark yet: the next start promotes. Scanning after it appears
    /// would hold the appender across the whole chain.
    fn promote_candidates(
        &self,
        candidates: &HashMap<[u8; 16], [u8; 32]>,
        stop: &AtomicBool,
    ) -> Result<(), QueryError> {
        let mut accs: HashMap<[u8; 16], Acc> = HashMap::new();
        let mut seen = Vec::new();
        let mut rescan = true;
        let mut published = false;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let anchor = match self.history_anchor(stop) {
                Ok(Some(pin)) => pin,
                Ok(None) => return Ok(()),
                Err(StoreError::Cancelled(_)) => return Ok(()),
                Err(e) => return Err(e),
            };
            if rescan {
                accs.clear();
                seen.clear();
                match self.scan_history_accs(
                    candidates,
                    &mut accs,
                    1,
                    anchor.height,
                    stop,
                    &mut seen,
                ) {
                    Ok(true) => {}
                    Ok(false) => return Ok(()),
                    Err(StoreError::Stale(_)) => continue,
                    Err(e) => return Err(e),
                }
                rescan = false;
            }
            let Some(wm) = self.sh_indexed_through_height() else {
                return Ok(());
            };
            let last = seen.last().map(|(height, _)| *height).unwrap_or(0);
            if last > wm {
                if history_scan_moved(&self.store, &seen)? {
                    rescan = true;
                    continue;
                }
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            }
            let tip = self.tip_height().map(|height| height.0).unwrap_or(0);
            let pin = tip.saturating_sub(SH_UTXO_REORG_LAG).min(wm).min(last);
            let gen = self.disconnect_gen.load(Ordering::Acquire);
            let keys: Vec<([u8; 16], [u8; 32])> = candidates
                .iter()
                .map(|(prefix, key)| (*prefix, *key))
                .collect();
            let mut step = PromoStep::Next;
            for (prefix, key) in keys {
                #[cfg(all(debug_assertions, feature = "testutil"))]
                run_history_row_hook();
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                match self.promote_one_key(
                    candidates,
                    &mut accs,
                    prefix,
                    key,
                    &mut seen,
                    pin,
                    gen,
                    stop,
                    &mut published,
                ) {
                    Ok(PromoStep::Next) => {}
                    Ok(other) => {
                        step = other;
                        break;
                    }
                    Err(e) => {
                        self.mark_sh_degraded(&format!("scripthash history install: {e}"));
                        return Err(e);
                    }
                }
            }
            match step {
                PromoStep::Next | PromoStep::Stop => return Ok(()),
                PromoStep::RestartScan | PromoStep::RestartPin => {
                    rescan = matches!(step, PromoStep::RestartScan);
                }
            }
        }
    }

    /// Owner is held for this key only. The appender covers the catch-up and
    /// the publish, not Class A and not the payload write.
    #[allow(clippy::too_many_arguments)] // scan cursor, pin, generation, stop, and the publish bit
    fn promote_one_key(
        &self,
        candidates: &HashMap<[u8; 16], [u8; 32]>,
        accs: &mut HashMap<[u8; 16], Acc>,
        prefix: [u8; 16],
        key: [u8; 32],
        seen: &mut Vec<(u32, Fk)>,
        pin: u32,
        gen: u64,
        stop: &AtomicBool,
        published: &mut bool,
    ) -> Result<PromoStep, QueryError> {
        let Some(_owner) = self.history_write_owner(stop)? else {
            return Ok(PromoStep::Stop);
        };
        match self.catch_up_under_appender(candidates, accs, seen, gen, stop)? {
            Catch::Stop => return Ok(PromoStep::Stop),
            Catch::Mismatch => return Ok(PromoStep::RestartScan),
            Catch::Restart => return Ok(PromoStep::RestartPin),
            Catch::Ready => {}
        }
        let Some(acc) = accs.get(&prefix) else {
            return Ok(PromoStep::Next);
        };
        let Some(script) = acc.script else {
            return Ok(PromoStep::Next);
        };
        if acc.disordered
            || acc.rows.len() < SH_MEGAKEY_MIN_FKS as usize
            || self.store.scripthash.history_stats(&key)?.is_some()
        {
            return Ok(PromoStep::Next);
        }
        let (live, ckpt_rows, ckpt_fk) = acc.at_pin(pin);
        let in_band =
            ckpt_rows > 0 && utxo_track_keeps_pack(false, live, ckpt_rows, self.utxo_track_max());
        let creates_at_pin: Vec<u64> = if in_band {
            acc.rows
                .iter()
                .filter_map(|(fk, row)| (row.pays && row.height <= pin).then_some(*fk))
                .collect()
        } else {
            Vec::new()
        };
        let mut pack_fks = Vec::new();
        if in_band {
            for fk in &creates_at_pin {
                if self.output_unspent_for_key(&script, Fk(*fk), pin)? {
                    pack_fks.push(*fk);
                }
            }
        }
        let slot = if in_band {
            match self.reserve_promoted_pack(&key, &pack_fks, stop)? {
                ReservedPack::Stop => return Ok(PromoStep::Stop),
                ReservedPack::Slot(slot) => slot,
            }
        } else {
            None
        };
        if let Some(slot) = &slot {
            self.write_promoted_pack(&key, slot, &pack_fks)?;
        }
        let _appender = self.sh.appender.lock().unwrap();
        let step = {
            let mut hold = PromoHold {
                candidates,
                accs,
                prefix,
                key: &key,
                seen,
                gen,
                stop,
                slot: slot.as_ref(),
            };
            self.abandon_unsettled_promotion(&mut hold)?
        };
        if let Some(step) = step {
            return Ok(step);
        }
        let Some(acc) = accs.get(&prefix) else {
            return Ok(PromoStep::Next);
        };
        let fks: Vec<Fk> = acc.rows.keys().copied().map(Fk).collect();
        let creates = acc.rows.values().filter(|row| row.pays).count() as u32;
        let stats = ShHistoryStats {
            tx_count: fks.len() as u32,
            funded_txo_count: acc.funded_n,
            funded_txo_sum: acc.funded_sum,
            spent_txo_count: acc.spent_n,
            spent_txo_sum: acc.spent_sum,
        };
        let ckpt = if in_band {
            Some(utxo_install_ckpt(
                slot.as_ref(),
                &pack_fks,
                ckpt_fk,
                pin,
                ckpt_rows,
            )?)
        } else {
            None
        };
        // The new head may already name this pack. Retiring it would let a
        // reader follow that head into a slab the freelist can hand out.
        if let Err(e) = self.store.scripthash.install_history_around(
            &key,
            &fks,
            creates,
            &stats,
            ckpt.as_ref(),
            &mut |publish| {
                let _seq = self.enter_sh_publish();
                publish()
            },
        ) {
            self.mark_sh_degraded(&format!("scripthash history install: {e}"));
            return Err(e);
        }
        if !*published {
            self.store.publish_sh_history_schema()?;
            *published = true;
        }
        drop(_appender);
        self.finish_utxo_slab_retirement()?;
        Ok(PromoStep::Next)
    }

    fn abandon_promoted(
        &self,
        key: &[u8; 32],
        slot: Option<&ReservedUtxo>,
    ) -> Result<(), QueryError> {
        if let Some(slot) = slot {
            self.store.scripthash.abandon_reserved_utxo(key, slot)?;
        }
        Ok(())
    }

    /// Reserve under the appender. `Stop` means the index is degraded or the
    /// worker was asked to stop before a slot existed.
    fn reserve_promoted_pack(
        &self,
        key: &[u8; 32],
        fks: &[u64],
        stop: &AtomicBool,
    ) -> Result<ReservedPack, QueryError> {
        let _appender = self.sh.appender.lock().unwrap();
        if self.promotion_halted(stop) {
            return Ok(ReservedPack::Stop);
        }
        Ok(ReservedPack::Slot(
            self.store.scripthash.reserve_promoted_pack(key, fks)?,
        ))
    }

    fn write_promoted_pack(
        &self,
        key: &[u8; 32],
        slot: &ReservedUtxo,
        fks: &[u64],
    ) -> Result<(), QueryError> {
        if let Err(e) = self.store.scripthash.write_reserved_utxo(key, slot, fks) {
            let _appender = self.sh.appender.lock().unwrap();
            self.abandon_promoted(key, Some(slot))?;
            return Err(e);
        }
        Ok(())
    }

    fn promotion_halted(&self, stop: &AtomicBool) -> bool {
        self.sh_degraded() || stop.load(Ordering::Relaxed)
    }

    /// The publish lock is held. Drop the reserved pack and report the step
    /// when `when` is set. The success path calls this with `when` clear.
    fn abandon_when(
        &self,
        hold: &PromoHold<'_>,
        when: bool,
        step: PromoStep,
    ) -> Result<Option<PromoStep>, QueryError> {
        if !when {
            return Ok(None);
        }
        self.abandon_promoted(hold.key, hold.slot)?;
        Ok(Some(step))
    }

    /// Recheck the scan under the appender. The first gate that fires abandons
    /// the reserved pack and tells the caller which pass to run next.
    fn abandon_unsettled_promotion(
        &self,
        hold: &mut PromoHold<'_>,
    ) -> Result<Option<PromoStep>, QueryError> {
        let gates: [fn(&Query, &mut PromoHold<'_>) -> Result<Option<PromoStep>, QueryError>; 6] = [
            Self::gate_halted,
            Self::gate_moved,
            Self::gate_gen,
            Self::gate_behind_wm,
            Self::gate_extend,
            Self::gate_acc,
        ];
        for gate in gates {
            if let Some(step) = gate(self, hold)? {
                return Ok(Some(step));
            }
        }
        Ok(None)
    }

    fn gate_halted(
        this: &Query,
        hold: &mut PromoHold<'_>,
    ) -> Result<Option<PromoStep>, QueryError> {
        this.abandon_when(hold, this.promotion_halted(hold.stop), PromoStep::Stop)
    }

    fn gate_moved(this: &Query, hold: &mut PromoHold<'_>) -> Result<Option<PromoStep>, QueryError> {
        let moved = history_scan_moved(&this.store, hold.seen)?;
        this.abandon_when(hold, moved, PromoStep::RestartScan)
    }

    fn gate_gen(this: &Query, hold: &mut PromoHold<'_>) -> Result<Option<PromoStep>, QueryError> {
        let restarted = this.disconnect_gen.load(Ordering::Acquire) != hold.gen;
        this.abandon_when(hold, restarted, PromoStep::RestartPin)
    }

    fn gate_behind_wm(
        this: &Query,
        hold: &mut PromoHold<'_>,
    ) -> Result<Option<PromoStep>, QueryError> {
        let Some(wm) = this.sh_indexed_through_height() else {
            return this.abandon_when(hold, true, PromoStep::Stop);
        };
        let last = hold.seen.last().map(|(height, _)| *height).unwrap_or(0);
        if last > wm {
            return this.abandon_when(hold, true, PromoStep::RestartPin);
        }
        Ok(None)
    }

    fn gate_extend(
        this: &Query,
        hold: &mut PromoHold<'_>,
    ) -> Result<Option<PromoStep>, QueryError> {
        let Some(wm) = this.sh_indexed_through_height() else {
            return Ok(None);
        };
        let last = hold.seen.last().map(|(height, _)| *height).unwrap_or(0);
        if wm <= last {
            return Ok(None);
        }
        let scanned = this.scan_history_accs(
            hold.candidates,
            hold.accs,
            last.saturating_add(1),
            wm,
            hold.stop,
            hold.seen,
        );
        Self::step_after_extend(this, hold, scanned)
    }

    fn step_after_extend(
        this: &Query,
        hold: &PromoHold<'_>,
        scanned: Result<bool, QueryError>,
    ) -> Result<Option<PromoStep>, QueryError> {
        match scanned {
            Ok(true) => Ok(None),
            Ok(false) => this.abandon_when(hold, true, PromoStep::Stop),
            Err(StoreError::Stale(_)) => this.abandon_when(hold, true, PromoStep::RestartScan),
            Err(e) => this.abandon_then_err(hold, e),
        }
    }

    fn abandon_then_err(
        &self,
        hold: &PromoHold<'_>,
        err: QueryError,
    ) -> Result<Option<PromoStep>, QueryError> {
        self.abandon_promoted(hold.key, hold.slot)?;
        Err(err)
    }

    fn gate_acc(this: &Query, hold: &mut PromoHold<'_>) -> Result<Option<PromoStep>, QueryError> {
        let skip = match hold.accs.get(&hold.prefix) {
            None => return this.abandon_when(hold, true, PromoStep::Next),
            Some(acc) => acc.disordered || acc.rows.len() < SH_MEGAKEY_MIN_FKS as usize,
        };
        this.abandon_when(hold, skip, PromoStep::Next)
    }

    /// Catch-up through the watermark. The caller holds the build owner.
    /// This holds the appender and drops it before returning.
    fn catch_up_under_appender(
        &self,
        candidates: &HashMap<[u8; 16], [u8; 32]>,
        accs: &mut HashMap<[u8; 16], Acc>,
        seen: &mut Vec<(u32, Fk)>,
        gen: u64,
        stop: &AtomicBool,
    ) -> Result<Catch, QueryError> {
        let _appender = self.sh.appender.lock().unwrap();
        if self.sh_degraded() || stop.load(Ordering::Relaxed) {
            return Ok(Catch::Stop);
        }
        if self.disconnect_gen.load(Ordering::Acquire) != gen {
            return Ok(Catch::Restart);
        }
        if history_scan_moved(&self.store, seen)? {
            return Ok(Catch::Mismatch);
        }
        let Some(wm) = self.sh_indexed_through_height() else {
            return Ok(Catch::Stop);
        };
        let last = seen.last().map(|(height, _)| *height).unwrap_or(0);
        if last > wm {
            return Ok(Catch::Restart);
        }
        if wm > last {
            match self.scan_history_accs(candidates, accs, last.saturating_add(1), wm, stop, seen) {
                Ok(true) => {}
                Ok(false) => return Ok(Catch::Stop),
                Err(StoreError::Stale(_)) => return Ok(Catch::Mismatch),
                Err(e) => return Err(e),
            }
        }
        Ok(Catch::Ready)
    }

    /// Build owner plus the appender. `None` when this pass must not write.
    ///
    /// The degraded flag is checked again after the appender is held. A
    /// connect or a disconnect can mark the index bad while this pass waits
    /// for that lock, and a rebuild cannot wipe until this owner is dropped.
    fn begin_history_write(
        &self,
        stop: &AtomicBool,
    ) -> Result<
        Option<(
            crate::sh_degraded::ShBuildGuard<'_>,
            std::sync::MutexGuard<'_, ()>,
        )>,
        QueryError,
    > {
        let Some(build) = self.history_write_owner(stop)? else {
            return Ok(None);
        };
        let appender = self.sh.appender.lock().unwrap();
        #[cfg(all(debug_assertions, feature = "testutil"))]
        run_history_install_hook();
        if self.sh_degraded() || stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        Ok(Some((build, appender)))
    }

    /// Publish schema 32 when a ver=3 page seen in discovery is still there.
    ///
    /// The guards drop before the chain scan. A missing watermark and a
    /// stop during that scan must not leave the page unpublished.
    fn publish_witnessed_history(
        &self,
        stop: &AtomicBool,
        keys: &[[u8; 32]],
        packed: &[PackedExtent],
    ) -> Result<(), QueryError> {
        if self.store.sh_history_schema_published()? {
            self.store.scripthash.note_history_live();
            return Ok(());
        }
        let Some(_write) = self.begin_history_write(stop)? else {
            return Ok(());
        };
        if self.witnessed_history_remains(keys, packed)? {
            self.store.scripthash.note_history_live();
            self.store.publish_sh_history_schema()?;
        }
        Ok(())
    }

    /// True when a ver=3 page seen before the lock is still there.
    ///
    /// Called with the appender held, so each read is direct. A spill keeps
    /// the old tail page `ver=3`, so this does not follow the head's new
    /// last page and it does not walk the packed index.
    fn witnessed_history_remains(
        &self,
        keys: &[[u8; 32]],
        packed: &[PackedExtent],
    ) -> Result<bool, QueryError> {
        for key in keys {
            if self.store.scripthash.history_stats(key)?.is_some() {
                return Ok(true);
            }
        }
        for ext in packed {
            if self.store.scripthash.packed_page_is_history(ext)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `None` when this pass must not write. The guard owns the SH build.
    fn history_write_owner(
        &self,
        stop: &AtomicBool,
    ) -> Result<Option<crate::sh_degraded::ShBuildGuard<'_>>, QueryError> {
        if self.sh_degraded() || stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let guard = match self.sh_build_acquire(Some(stop)) {
            Ok(guard) => guard,
            Err(StoreError::Cancelled(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        if self.sh_degraded() || stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        Ok(Some(guard))
    }

    /// Indexed height, its header, and the last tx fk of that block.
    ///
    /// Disconnect removes the header before it lowers the watermark, and it
    /// holds the appender across that window. This pass does not, so a
    /// missing header is waited out. `stop` ends the wait. A missing tx
    /// range is still corrupt.
    fn history_anchor(&self, stop: &AtomicBool) -> Result<Option<HistoryAnchor>, QueryError> {
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(StoreError::Cancelled("scripthash history upgrade stopped"));
            }
            let Some(height) = self.sh_indexed_through_height() else {
                return Ok(None);
            };
            let Some(header_fk) = self.store.confirmed.get(Height(height))? else {
                if self.sh_indexed_through_height() != Some(height) {
                    continue;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            };
            let Some((_first, n)) = self.store.header_txs.get_range(header_fk)? else {
                return Err(StoreError::Corrupt(
                    "scripthash history upgrade height has no txs",
                ));
            };
            if n == 0 {
                return Ok(None);
            }
            return Ok(Some(HistoryAnchor { height }));
        }
    }

    /// Outputs and spends of candidate keys in confirmed heights `from..=to`.
    ///
    /// Each height contributes its own tx range. Archive order is not chain
    /// order, so a tip whose fks sit below an earlier block is still scanned.
    /// Spends are the inputs of those txs, including a spend of an output
    /// created at a lower height. A later block's spender is outside this
    /// range, so connect appends it. `false` means `stop` was set and the
    /// caller must not install. A missing header is a stale read:
    /// disconnect can drop it before the watermark moves.
    fn scan_history_accs(
        &self,
        candidates: &HashMap<[u8; 16], [u8; 32]>,
        accs: &mut HashMap<[u8; 16], Acc>,
        from: u32,
        to: u32,
        stop: &AtomicBool,
        seen: &mut Vec<(u32, Fk)>,
    ) -> Result<bool, QueryError> {
        if from == 0 || from > to {
            return Ok(true);
        }
        let genesis = self.genesis_coinbase_fk()?;
        for h in from..=to {
            if stop.load(Ordering::Relaxed) {
                return Ok(false);
            }
            #[cfg(all(debug_assertions, feature = "testutil"))]
            run_history_scan_hook(h);
            let Some(header_fk) = self.store.confirmed.get(Height(h))? else {
                return Err(StoreError::Stale(
                    "scripthash history upgrade height has no header",
                ));
            };
            seen.push((h, header_fk));
            let Some((first, n)) = self.store.header_txs.get_range(header_fk)? else {
                return Err(StoreError::Corrupt(
                    "scripthash history upgrade height has no txs",
                ));
            };
            for i in 0..n {
                let fk = Fk(first.0.saturating_add(u64::from(i)));
                self.scan_history_tx(candidates, accs, fk, genesis, h)?;
            }
        }
        Ok(true)
    }

    fn scan_history_tx(
        &self,
        candidates: &HashMap<[u8; 16], [u8; 32]>,
        accs: &mut HashMap<[u8; 16], Acc>,
        fk: Fk,
        genesis: Option<Fk>,
        height: u32,
    ) -> Result<(), QueryError> {
        let (_tx, outs) = self.store.get_tx_meta_and_outputs(fk)?;
        let is_genesis = Some(fk) == genesis;
        for out in &outs {
            if !crate::scripthash::history_script_pays_script(&out.script) {
                continue;
            }
            let hash = script_hash(&out.script);
            let mut prefix = [0u8; 16];
            prefix.copy_from_slice(&hash[..16]);
            if !candidates.contains_key(&prefix) {
                continue;
            }
            if !is_genesis {
                accs.entry(prefix)
                    .or_default()
                    .note_fund(fk, out.value, height, &hash)?;
            }
        }
        if is_genesis {
            return Ok(());
        }
        let (_meta, prevs) = self.store.get_tx_meta_and_prevouts(fk)?;
        for (create_fk, vout) in prevs {
            if create_fk.is_null() {
                continue;
            }
            let parent = self.tx_output_run_class_a(create_fk)?;
            let Some(out) = parent.get(vout as usize) else {
                return Err(StoreError::Corrupt("scripthash history spend vout"));
            };
            if !crate::scripthash::history_script_pays_script(&out.script) {
                continue;
            }
            let hash = script_hash(&out.script);
            let mut prefix = [0u8; 16];
            prefix.copy_from_slice(&hash[..16]);
            if !candidates.contains_key(&prefix) {
                continue;
            }
            accs.entry(prefix)
                .or_default()
                .note_spend(fk, out.value, height, &hash)?;
        }
        Ok(())
    }
}

struct HistoryAnchor {
    height: u32,
}

#[derive(Clone, Copy)]
enum PromoStep {
    Next,
    RestartScan,
    RestartPin,
    Stop,
}

enum Catch {
    Ready,
    Stop,
    Mismatch,
    Restart,
}

enum ReservedPack {
    Stop,
    Slot(Option<ReservedUtxo>),
}

/// Borrowed scan the publish lock rechecks one gate at a time.
struct PromoHold<'a> {
    candidates: &'a HashMap<[u8; 16], [u8; 32]>,
    accs: &'a mut HashMap<[u8; 16], Acc>,
    prefix: [u8; 16],
    key: &'a [u8; 32],
    seen: &'a mut Vec<(u32, Fk)>,
    gen: u64,
    stop: &'a AtomicBool,
    slot: Option<&'a ReservedUtxo>,
}

/// A scanned height now confirms a different header. The unlocked pass mixed
/// in another fork and must be discarded.
fn history_scan_moved(store: &Store, seen: &[(u32, Fk)]) -> Result<bool, StoreError> {
    for (height, header_fk) in seen {
        if store.confirmed.get(Height(*height))? != Some(*header_fk) {
            return Ok(true);
        }
    }
    Ok(false)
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

/// The library target disables unit tests. The suite calls this to prove a
/// suffix scan records a spend of an output created before that suffix.
#[cfg(all(debug_assertions, feature = "testutil"))]
#[doc(hidden)]
pub fn prove_history_suffix_keeps_an_earlier_spend() {
    use crate::testutil::{tiny_query_labeled, FixtureChain};

    const COIN: u64 = 50_0000_0000;
    let script_a = vec![0x51];
    let script_f = vec![0x53];
    let script_other = vec![0x55];
    let (dir, q) = tiny_query_labeled("sh-history-suffix-scan");
    let _keep = dir;

    let header0 = suffix_header(0, Fk::NULL, None);
    let genesis = suffix_tx(
        0,
        0xcb,
        vec![suffix_coinbase(0)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    q.set_genesis_coinbase_txid(genesis.tx.txid);
    let prev0 = q
        .connect_block(Height(0), &header0, &[genesis])
        .expect("genesis");

    let fund = suffix_tx(
        0,
        0xcc,
        vec![suffix_coinbase(1)],
        vec![OutputRecord::unspent(COIN, script_f.clone())],
    );
    let fund_txid = fund.tx.txid;
    let payer = suffix_tx(
        1,
        0xcc,
        vec![InputRecord {
            prev_txid: fund_txid,
            parent: rbitcoin_store::InputParent::Prevout {
                create_fk: Fk(1),
                vout: 0,
            },
            sequence: u32::MAX,
            script_sig: vec![1],
            witness: vec![],
        }],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    let payer_txid = payer.tx.txid;
    let header1 = suffix_header(1, prev0, Some(header0.hash));
    let prev1 = q
        .connect_block(Height(1), &header1, &[fund, payer])
        .expect("payer");

    let spend = suffix_tx(
        2,
        0xcd,
        vec![InputRecord {
            prev_txid: payer_txid,
            parent: rbitcoin_store::InputParent::Prevout {
                create_fk: Fk(1),
                vout: 0,
            },
            sequence: u32::MAX,
            script_sig: vec![2],
            witness: vec![],
        }],
        vec![OutputRecord::unspent(COIN, script_other)],
    );
    let spend_txid = spend.tx.txid;
    let header2 = suffix_header(2, prev1, Some(header1.hash));
    q.connect_block(
        Height(2),
        &header2,
        &[
            suffix_tx(
                0,
                0xcd,
                vec![suffix_coinbase(2)],
                vec![OutputRecord::unspent(COIN, script_f)],
            ),
            spend,
        ],
    )
    .expect("spend");

    let spend_fk = q
        .store
        .get_fk_by_txid_tip(&spend_txid)
        .expect("spend fk")
        .expect("spend confirmed");
    let pin_h = q
        .history_anchor(&AtomicBool::new(false))
        .expect("anchor")
        .expect("indexed height")
        .height;
    assert_eq!(pin_h, 2, "the spend block is the pin");

    let hash = script_hash(&script_a);
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&hash[..16]);
    let mut candidates = HashMap::new();
    candidates.insert(prefix, hash);
    let mut accs = HashMap::new();
    let stop = AtomicBool::new(false);
    assert!(q
        .scan_history_accs(&candidates, &mut accs, 1, 1, &stop, &mut Vec::new())
        .expect("prefix"));
    let prefix_acc = accs.get(&prefix).expect("the payer is a candidate row");
    assert!(
        !prefix_acc.rows.contains_key(&spend_fk.0),
        "height 1 ends before the spend"
    );
    assert_eq!(prefix_acc.spent_n, 0);
    assert!(q
        .scan_history_accs(&candidates, &mut accs, 2, 2, &stop, &mut Vec::new())
        .expect("suffix"));
    let acc = accs.get(&prefix).expect("suffix keeps the candidate");
    assert_eq!(acc.rows.get(&spend_fk.0).map(|row| row.pays), Some(false));
    assert_eq!(acc.spent_n, 1);
}

#[cfg(all(debug_assertions, feature = "testutil"))]
fn suffix_tx(
    i: u32,
    mark: u8,
    inputs: Vec<InputRecord>,
    outputs: Vec<OutputRecord>,
) -> crate::TxApply {
    let mut txid = [0u8; 32];
    txid[0..4].copy_from_slice(&i.to_le_bytes());
    txid[31] = mark;
    crate::TxApply {
        tx: TxRecord {
            txid,
            version: 1,
            locktime: 0,
            input_count: inputs.len() as u32,
            output_count: outputs.len() as u32,
        },
        inputs,
        outputs,
    }
}

#[cfg(all(debug_assertions, feature = "testutil"))]
fn suffix_header(h: u32, prev: Fk, parent_hash: Option<[u8; 32]>) -> HeaderRecord {
    let mut merkle = [0u8; 32];
    merkle[0..4].copy_from_slice(&h.to_le_bytes());
    merkle[4] = 0xcd;
    let bits = rbitcoin_consensus::REGTEST_POW_BITS;
    let hash = match parent_hash {
        None => merkle,
        Some(ph) => rbitcoin_store::block_header_hash(1, &ph, &merkle, h + 1, bits, h),
    };
    HeaderRecord {
        prev_fk: prev,
        version: 1,
        timestamp: h + 1,
        bits,
        nonce: h,
        merkle_root: merkle,
        hash,
        size: 0,
        weight: 0,
    }
}

#[cfg(all(debug_assertions, feature = "testutil"))]
fn suffix_coinbase(h: u32) -> InputRecord {
    InputRecord {
        prev_txid: [0u8; 32],
        parent: rbitcoin_store::InputParent::Coinbase,
        sequence: u32::MAX,
        script_sig: vec![h as u8],
        witness: vec![],
    }
}
