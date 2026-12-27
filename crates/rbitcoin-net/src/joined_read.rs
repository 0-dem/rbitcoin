//! A reply joined from the chain and the mempool, read from one state of both.
//!
//! [`joined_read`] samples the pool's settle generation, then the reader pins
//! its view through [`JoinedRead::pin`]. The pool answers "is it there" only
//! through [`JoinedRead`], which notes every answer that could be wrong while
//! the tip moves. The reply leaves only after those answers are checked, and
//! a retry starts from a new sample and a new pin. The generation has no
//! public reader, so a handler cannot skip the check or carry a generation
//! into a retry.

use crate::tx_relay::{
    pool_settle, pool_settle_for_coins, ElectrumMempoolItem, MempoolHub, MempoolOutpoint,
    PoolOutpoint, SETTLE_WAITS,
};
use bitcoin::{OutPoint, Transaction, Txid};
use rbitcoin_query::{ChainView, ChainViewKind, Query, QueryError};
use rbitcoin_store::StoreError;
use std::cell::Cell;
use std::time::Instant;

/// Samples before [`joined_read`] gives up on a chain that keeps moving.
const JOINED_READ_SAMPLES: u32 = 8;

/// What a read does while a connect, disconnect or reorg holds the pool.
#[derive(Clone, Copy, Debug)]
pub enum HoldWait {
    /// Wait up to [`crate::SETTLE_WAIT_MAX`], then read anyway. What the read
    /// finds is an answer, what it misses is not.
    Bounded,
    /// Wait up to [`crate::COIN_SETTLE_WAIT_MAX`] from the instant, then refuse.
    Coins(Instant),
    /// Refuse at once.
    Never,
}

/// Why a read is not an answer.
#[derive(Debug)]
pub enum ReadRefused {
    /// The pool is held. A new sample is refused too until the hold ends.
    Held,
    /// The tip moved during the read.
    Moved,
    Store(StoreError),
}

impl From<ReadRefused> for StoreError {
    fn from(refused: ReadRefused) -> Self {
        match refused {
            ReadRefused::Held | ReadRefused::Moved => StoreError::Stale("chain view moved"),
            ReadRefused::Store(e) => e,
        }
    }
}

/// One attempt at a joined reply: the chain, and the pool as of one sample.
///
/// A pool answer that names a transaction stands by itself. A miss, or a
/// list, does not: a transaction of a block that is connecting or was
/// disconnected can be in neither place for a moment. Those answers are
/// checked when the read ends.
pub struct JoinedRead<'a> {
    query: &'a Query,
    /// `None` without a pool, and at a named block, which never meets it.
    pool: Option<&'a MempoolHub>,
    gen: u64,
    at_block: bool,
    view: Cell<Option<ChainView>>,
    needs_settled: Cell<bool>,
    moved: Cell<bool>,
}

impl<'a> JoinedRead<'a> {
    pub fn query(&self) -> &'a Query {
        self.query
    }

    /// Whether this read is at a named block and leaves the pool out.
    pub fn is_at_block(&self) -> bool {
        self.at_block
    }

    /// The view this read pinned, if it has.
    pub fn view(&self) -> Option<ChainView> {
        self.view.get()
    }

    /// Pin the view of this read, once. It is after the pool sample, so a
    /// block that connects after the pin moves the generation. `None` on an
    /// empty chain.
    pub fn pin(&self, kind: ChainViewKind) -> Result<Option<ChainView>, QueryError> {
        if self.view.get().is_none() {
            self.view.set(self.query.pin_view(kind, None)?);
        }
        Ok(self.view.get())
    }

    /// The answer depends on something this read did not find, so it needs
    /// the check even if no pool lookup missed.
    pub fn needs_settled(&self) {
        self.needs_settled.set(true);
    }

    /// Something this read found is gone from its own view: the tip moved
    /// under it, so whatever it goes on to answer is dropped and the read is
    /// run again. This holds without a pool too, where no generation shows
    /// it. Returns the error to leave with.
    pub fn moved(&self) -> StoreError {
        self.moved.set(true);
        StoreError::Stale("chain view moved")
    }

    fn found<T>(&self, hit: Option<T>) -> Option<T> {
        if hit.is_none() {
            self.needs_settled();
        }
        hit
    }

    pub fn pool_tx(&self, txid: &Txid) -> Option<Transaction> {
        self.found(self.pool.and_then(|m| m.get_tx(txid)))
    }

    pub fn pool_holds(&self, txid: &Txid) -> bool {
        self.found(self.pool.filter(|m| m.contains(txid))).is_some()
    }

    /// The pooled tx that spends `op`.
    pub fn pool_spender(&self, op: &OutPoint) -> Option<Txid> {
        self.found(self.pool.and_then(|m| m.spending_txid(op)))
    }

    /// The pool's funder and spender of `op`, from one look at the pool.
    pub fn pool_outpoint(&self, op: &OutPoint) -> PoolOutpoint {
        self.needs_settled();
        self.pool
            .map(|m| m.outpoint_pool_status(op))
            .unwrap_or_default()
    }

    /// The pool's word on each of `ops`, from one look at the pool.
    pub fn pool_overlays(&self, ops: &[OutPoint]) -> Vec<MempoolOutpoint> {
        self.needs_settled();
        match self.pool {
            Some(m) => m.outpoint_overlays(ops),
            None => ops.iter().map(|_| MempoolOutpoint::Unspent(None)).collect(),
        }
    }

    /// The script's pooled txs, in `get_mempool` order.
    pub fn pool_script_txs(&self, scripthash: &[u8; 32]) -> Vec<ElectrumMempoolItem> {
        self.needs_settled();
        self.pool
            .map(|m| m.scripthash_mempool(scripthash))
            .unwrap_or_default()
    }

    /// Txid and fee of the script's pooled txs, by internal txid bytes.
    pub fn pool_script_fees(&self, scripthash: &[u8; 32]) -> Vec<([u8; 32], i64)> {
        self.needs_settled();
        self.pool
            .map(|m| m.scripthash_mempool_fees(scripthash))
            .unwrap_or_default()
    }

    pub fn pool_indexes(&self, scripthash: &[u8; 32], txid: &Txid) -> bool {
        self.found(
            self.pool
                .filter(|m| m.scripthash_indexes_tx(scripthash, txid)),
        )
        .is_some()
    }

    /// What the pool adds to the script's confirmed balance, in sats.
    pub fn pool_script_delta(&self, scripthash: &[u8; 32]) -> Result<i64, QueryError> {
        self.needs_settled();
        self.pool
            .map_or(Ok(0), |m| m.scripthash_unconfirmed_delta(scripthash))
    }

    /// End the attempt: every answer that needs a settled pool had one, and
    /// the view is still on the chain.
    fn finish(&self) -> Result<(), ReadRefused> {
        if self.moved.get() {
            return Err(ReadRefused::Moved);
        }
        if let (Some(pool), true) = (self.pool, self.needs_settled.get()) {
            let now = pool.pool_settle_gen();
            if self.gen % 2 == 1 || now != self.gen {
                SETTLE_WAITS.refused.add(1);
                return Err(if now == self.gen {
                    ReadRefused::Held
                } else {
                    ReadRefused::Moved
                });
            }
        }
        match self.view.get() {
            Some(view) if !view.still_live(self.query).map_err(ReadRefused::Store)? => {
                Err(ReadRefused::Moved)
            }
            _ => Ok(()),
        }
    }
}

/// Run `f` once on a new sample, and hand out its answer if it is one.
pub fn joined_read_once<T>(
    query: &Query,
    mempool: Option<&MempoolHub>,
    wait: HoldWait,
    f: impl FnOnce(&JoinedRead<'_>) -> T,
) -> Result<T, ReadRefused> {
    let gen = match (mempool, wait) {
        (None, _) => 0,
        (Some(_), HoldWait::Bounded) => pool_settle(mempool),
        (Some(m), HoldWait::Coins(since)) => pool_settle_for_coins(m, since),
        (Some(m), HoldWait::Never) => m.pool_settle_gen(),
    };
    if gen % 2 == 1 && !matches!(wait, HoldWait::Bounded) {
        if matches!(wait, HoldWait::Coins(_)) {
            SETTLE_WAITS.refused.add(1);
        }
        return Err(ReadRefused::Held);
    }
    let read = JoinedRead {
        query,
        pool: mempool,
        gen,
        at_block: false,
        view: Cell::new(None),
        needs_settled: Cell::new(false),
        moved: Cell::new(false),
    };
    let out = f(&read);
    read.finish()?;
    Ok(out)
}

/// Run `f` at a named block, already pinned as `view`. It never meets the
/// pool, so it neither waits for a hold nor is refused for one.
/// [`ReadRefused::Moved`] when the block left the chain meanwhile.
pub fn joined_read_at<T>(
    query: &Query,
    view: ChainView,
    f: impl FnOnce(&JoinedRead<'_>) -> T,
) -> Result<T, ReadRefused> {
    let read = JoinedRead {
        query,
        pool: None,
        gen: 0,
        at_block: true,
        view: Cell::new(Some(view)),
        needs_settled: Cell::new(false),
        moved: Cell::new(false),
    };
    let out = f(&read);
    read.finish()?;
    Ok(out)
}

/// Run `f` until its answer is one, each time on a new sample and a new pin.
/// [`StoreError::Stale`] when the pool stays held or the chain keeps moving.
///
/// Waits out a hold, so it runs off the reactor.
pub fn joined_read<T>(
    query: &Query,
    mempool: Option<&MempoolHub>,
    mut f: impl FnMut(&JoinedRead<'_>) -> T,
) -> Result<T, StoreError> {
    let mut samples = 1;
    loop {
        match joined_read_once(query, mempool, HoldWait::Bounded, &mut f) {
            Err(ReadRefused::Moved) if samples < JOINED_READ_SAMPLES => samples += 1,
            out => return out.map_err(StoreError::from),
        }
    }
}
