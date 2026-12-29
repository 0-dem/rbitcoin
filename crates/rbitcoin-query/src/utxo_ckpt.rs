//! One checkpoint worker. Connect and queries only enqueue.
//!
//! Class A runs without the scripthash appender. The commit takes that lock
//! again, rechecks the pin, and stamps or writes nothing.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use rbitcoin_primitives::{Fk, Height};
use rbitcoin_store::scripthash::SH_UTXO_REORG_LAG;

use crate::scripthash::history_script_pays_script;
use crate::{Query, QueryError};

const UTXO_CKPT_QUEUE_CAP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UtxoCkptOp {
    Reseed,
    Compact,
    Repack,
}

struct UtxoCkptInner {
    jobs: VecDeque<([u8; 32], UtxoCkptOp)>,
    seen: HashSet<([u8; 32], u8)>,
}

pub struct UtxoCkptQueue {
    inner: Mutex<UtxoCkptInner>,
    /// Held for one job, and across a rebuild wipe.
    exec: Mutex<()>,
    pause: AtomicBool,
}

impl Default for UtxoCkptQueue {
    fn default() -> Self {
        Self {
            inner: Mutex::new(UtxoCkptInner {
                jobs: VecDeque::new(),
                seen: HashSet::new(),
            }),
            exec: Mutex::new(()),
            pause: AtomicBool::new(false),
        }
    }
}

fn op_tag(op: UtxoCkptOp) -> u8 {
    match op {
        UtxoCkptOp::Reseed => 1,
        UtxoCkptOp::Compact => 2,
        UtxoCkptOp::Repack => 3,
    }
}

impl UtxoCkptQueue {
    pub fn try_push(&self, key: &[u8; 32], op: UtxoCkptOp) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let tag = (*key, op_tag(op));
        if inner.seen.contains(&tag) || inner.jobs.len() >= UTXO_CKPT_QUEUE_CAP {
            return false;
        }
        inner.seen.insert(tag);
        inner.jobs.push_back((*key, op));
        true
    }

    pub fn reseed_queued(&self, key: &[u8; 32]) -> bool {
        self.inner
            .lock()
            .unwrap()
            .seen
            .contains(&(*key, op_tag(UtxoCkptOp::Reseed)))
    }

    fn pop(&self) -> Option<([u8; 32], UtxoCkptOp)> {
        let mut inner = self.inner.lock().unwrap();
        let job = inner.jobs.pop_front()?;
        inner.seen.remove(&(job.0, op_tag(job.1)));
        Some(job)
    }

    /// Block a new job and wait until the current one returns.
    pub fn enter_rebuild(&self) -> MutexGuard<'_, ()> {
        self.pause.store(true, Ordering::Release);
        self.exec.lock().unwrap()
    }

    pub fn leave_rebuild(&self, guard: MutexGuard<'_, ()>) {
        drop(guard);
        self.pause.store(false, Ordering::Release);
    }
}

impl Query {
    /// Queue a re-seed when this `NONE` key is inside the enter band.
    /// Does not walk and does not wait.
    pub(crate) fn note_utxo_reseed(&self, key: &[u8; 32]) -> Result<(), QueryError> {
        if self
            .store
            .scripthash
            .utxo_reseed_ready(key, rbitcoin_store::scripthash::SH_UTXO_TRACK_MAX_DEFAULT)?
        {
            self.utxo_ckpt.try_push(key, UtxoCkptOp::Reseed);
        }
        Ok(())
    }

    #[doc(hidden)]
    pub fn utxo_reseed_queued(&self, key: &[u8; 32]) -> bool {
        self.utxo_ckpt.reseed_queued(key)
    }

    /// Run one queued checkpoint job. `false` when the queue is empty or a
    /// rebuild holds the worker. The Class A walk does not hold the appender.
    #[doc(hidden)]
    pub fn run_utxo_ckpt_once(&self) -> Result<bool, QueryError> {
        let _exec = self.utxo_ckpt.exec.lock().unwrap();
        if self.utxo_ckpt.pause.load(Ordering::Acquire) {
            return Ok(false);
        }
        let Some((key, op)) = self.utxo_ckpt.pop() else {
            return Ok(false);
        };
        let result = match op {
            UtxoCkptOp::Reseed => self.reseed_utxo_key(&key),
            UtxoCkptOp::Compact | UtxoCkptOp::Repack => Ok(()),
        };
        if let Err(e) = &result {
            rbitcoin_log::warn!("scripthash utxo checkpoint: {e}");
        }
        result?;
        Ok(true)
    }

    fn utxo_worker_pin(&self) -> Option<u32> {
        let tip = self.tip_height()?.0;
        let through = self.sh_indexed_through_height()?;
        Some(tip.saturating_sub(SH_UTXO_REORG_LAG).min(through))
    }

    /// Unspent create fks at or below `pin`, plus the history fk and row
    /// count the stamp records. No appender.
    fn reseed_unspent_at(
        &self,
        key: &[u8; 32],
        pin: u32,
    ) -> Result<(Vec<u64>, u64, u32), QueryError> {
        let fks = self.sh_create_fks(key)?;
        let heights = self.store.tx_height_get_batch(&fks)?;
        let mut kept = Vec::new();
        let mut ckpt_fk = 0u64;
        let mut rows = 0u32;
        for (fk, height) in fks.iter().zip(heights) {
            let Some(height) = height else {
                continue;
            };
            if height > pin {
                break;
            }
            rows = rows.saturating_add(1);
            ckpt_fk = fk.0;
            if !self.output_unspent_for_key(key, *fk, pin)? {
                continue;
            }
            kept.push(fk.0);
        }
        Ok((kept, ckpt_fk, rows))
    }

    fn output_unspent_for_key(&self, key: &[u8; 32], fk: Fk, pin: u32) -> Result<bool, QueryError> {
        let (_tx, outputs) = self.store.get_tx_meta_and_outputs(fk)?;
        for (vout, output) in outputs.iter().enumerate() {
            if rbitcoin_store::script_hash(&output.script) != *key
                || !history_script_pays_script(&output.script)
            {
                continue;
            }
            let vout = u32::try_from(vout).unwrap_or(u32::MAX);
            let spent =
                self.store
                    .has_confirmed_strong_spender_create_at(fk, vout, None, Some(pin))?;
            if !spent {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn reseed_utxo_key(&self, key: &[u8; 32]) -> Result<(), QueryError> {
        let Some(pin) = self.utxo_worker_pin() else {
            return Ok(());
        };
        let gen = self.disconnect_gen.load(Ordering::Acquire);
        let before = self
            .header_at_height(Height(pin))?
            .map(|(_, header)| header.hash);
        let (fks, ckpt_fk, rows) = self.reseed_unspent_at(key, pin)?;
        let _appender = self.sh.appender.lock().unwrap();
        if self.sh_degraded() || self.disconnect_gen.load(Ordering::Acquire) != gen {
            return Ok(());
        }
        let after = self
            .header_at_height(Height(pin))?
            .map(|(_, header)| header.hash);
        if before != after {
            return Ok(());
        }
        if !self
            .store
            .scripthash
            .utxo_reseed_ready(key, rbitcoin_store::scripthash::SH_UTXO_TRACK_MAX_DEFAULT)?
        {
            return Ok(());
        }
        self.store
            .scripthash
            .replace_utxo_checkpoint(key, &fks, ckpt_fk, pin, rows)?;
        Ok(())
    }
}

/// Background drain. Stops when `stop` is set, between jobs.
pub fn utxo_ckpt_worker(query: &Query, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        match query.run_utxo_ckpt_once() {
            Ok(true) => {}
            Ok(false) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                rbitcoin_log::warn!("scripthash utxo checkpoint: {e}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Spawn [`utxo_ckpt_worker`]. The caller joins the handle at shutdown.
pub fn spawn_utxo_ckpt_worker(
    query: std::sync::Arc<Query>,
    stop: std::sync::Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("rbtc-sh-utxo".into())
        .spawn(move || utxo_ckpt_worker(&query, &stop))
        .expect("spawn sh utxo checkpoint")
}
