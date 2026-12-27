//! The order of the main locks, held by their types.
//!
//! [`LockRank`] is the order. A lock that has a rank is an [`OrderedMutex`],
//! an [`OrderedRwLock`] or the [`ConnectLock`], and the std lock inside is
//! private, so there is no way to take one without the check: a thread takes
//! a ranked lock only while every ranked lock it holds comes before it. The
//! same rank again is refused too, also as a second read, because a writer
//! that waits between two reads of one thread stops both. A refused lock
//! panics on the first run that reaches it, whatever the other threads do.
//! The deadlock it stands for needs a lost race.
//!
//! A `try_` lock does not wait, so it is not checked. What it takes counts
//! as held. A caller that tries first and then waits calls `check_order`
//! before the try, or the check would need the race it is there to replace.
//!
//! `check_wait` is the same rule for a thread that waits on another one,
//! and `jobs_after` keeps the jobs of that other thread to it.

use std::cell::Cell;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::sync::{
    LockResult, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
    TryLockError, TryLockResult,
};

/// The main locks, first to last. A thread takes them in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LockRank {
    /// `ChainHub::header_rewind`: one IBD header rewind at a time.
    HeaderRewind,
    /// The IBD coordinator's work state (`shared`).
    Coordinator,
    /// `ChainHub::connect_lock`: tip connect, disconnect and reorg.
    Connect,
    /// `MempoolHub::template_prev`: the tip the pool is stripped for. A
    /// template hold keeps it for a whole connect or reorg.
    TemplatePrev,
    /// `MempoolHub::inner`: the mempool graph and store.
    Pool,
}

const RANKS: usize = LockRank::Pool as usize + 1;

thread_local! {
    /// Ranked guards this thread holds, by rank. More than one of a rank is
    /// a `try_` lock beside another.
    static HELD: Cell<[u8; RANKS]> = const { Cell::new([0; RANKS]) };
}

/// The last rank in the order that this thread holds at or after `rank`.
fn held_from(rank: LockRank) -> Option<LockRank> {
    use LockRank::{Connect, Coordinator, HeaderRewind, Pool, TemplatePrev};
    let held = HELD.with(Cell::get);
    [Pool, TemplatePrev, Connect, Coordinator, HeaderRewind]
        .into_iter()
        .find(|r| held[*r as usize] > 0)
        .filter(|r| *r >= rank)
}

/// Panics when this thread holds `rank` or a lock after it. `what` is a lock
/// about to be taken, or a thread about to be waited for whose jobs take
/// `rank`.
#[track_caller]
pub(crate) fn check_wait(what: impl std::fmt::Debug, rank: LockRank) {
    if let Some(held) = held_from(rank) {
        panic!("lock order: {what:?} waited for while this thread is at {held:?}");
    }
}

/// Marks this worker thread for as long as the result lives: its jobs take
/// only locks after `rank`. A caller may then hold `rank` while it waits for
/// a job, and a job that takes `rank` or an earlier lock is refused.
pub(crate) fn jobs_after(rank: LockRank) -> Held {
    Held::enter(rank)
}

/// A rank this thread holds. Stays on its thread, as std guards do.
pub(crate) struct Held(LockRank, PhantomData<*const ()>);

impl Held {
    fn enter(rank: LockRank) -> Self {
        let mut held = HELD.with(Cell::get);
        held[rank as usize] += 1;
        HELD.with(|c| c.set(held));
        Self(rank, PhantomData)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut held = HELD.with(Cell::get);
        held[self.0 as usize] -= 1;
        HELD.with(|c| c.set(held));
    }
}

/// A std guard of a ranked lock.
pub struct Ordered<G> {
    guard: G,
    _held: Held,
}

impl<G> Ordered<G> {
    fn new(guard: G, rank: LockRank) -> Self {
        Self {
            guard,
            _held: Held::enter(rank),
        }
    }

    fn result(guard: LockResult<G>, rank: LockRank) -> LockResult<Self> {
        match guard {
            Ok(guard) => Ok(Self::new(guard, rank)),
            Err(e) => Err(PoisonError::new(Self::new(e.into_inner(), rank))),
        }
    }

    fn try_result(guard: TryLockResult<G>, rank: LockRank) -> TryLockResult<Self> {
        match guard {
            Ok(guard) => Ok(Self::new(guard, rank)),
            Err(TryLockError::WouldBlock) => Err(TryLockError::WouldBlock),
            Err(TryLockError::Poisoned(e)) => Err(TryLockError::Poisoned(PoisonError::new(
                Self::new(e.into_inner(), rank),
            ))),
        }
    }
}

impl<G: Deref> Deref for Ordered<G> {
    type Target = G::Target;
    fn deref(&self) -> &G::Target {
        &self.guard
    }
}

impl<G: DerefMut> DerefMut for Ordered<G> {
    fn deref_mut(&mut self) -> &mut G::Target {
        &mut self.guard
    }
}

/// A `Mutex` with a place in the [`LockRank`] order.
pub struct OrderedMutex<T> {
    rank: LockRank,
    lock: Mutex<T>,
}

impl<T> OrderedMutex<T> {
    pub const fn new(rank: LockRank, value: T) -> Self {
        Self {
            rank,
            lock: Mutex::new(value),
        }
    }

    #[track_caller]
    pub fn lock(&self) -> LockResult<Ordered<MutexGuard<'_, T>>> {
        check_wait(self.rank, self.rank);
        Ordered::result(self.lock.lock(), self.rank)
    }

    pub fn try_lock(&self) -> TryLockResult<Ordered<MutexGuard<'_, T>>> {
        Ordered::try_result(self.lock.try_lock(), self.rank)
    }

    /// The check of [`Self::lock`], for a caller that may wait after a try.
    #[track_caller]
    pub fn check_order(&self) {
        check_wait(self.rank, self.rank);
    }

    pub fn into_inner(self) -> LockResult<T> {
        self.lock.into_inner()
    }
}

/// An `RwLock` with a place in the [`LockRank`] order.
pub struct OrderedRwLock<T> {
    rank: LockRank,
    lock: RwLock<T>,
}

impl<T> OrderedRwLock<T> {
    pub const fn new(rank: LockRank, value: T) -> Self {
        Self {
            rank,
            lock: RwLock::new(value),
        }
    }

    #[track_caller]
    pub fn read(&self) -> LockResult<Ordered<RwLockReadGuard<'_, T>>> {
        check_wait(self.rank, self.rank);
        Ordered::result(self.lock.read(), self.rank)
    }

    #[track_caller]
    pub fn write(&self) -> LockResult<Ordered<RwLockWriteGuard<'_, T>>> {
        check_wait(self.rank, self.rank);
        Ordered::result(self.lock.write(), self.rank)
    }

    /// The check of [`Self::read`] and [`Self::write`], for a caller that may
    /// wait after a try.
    #[track_caller]
    pub fn check_order(&self) {
        check_wait(self.rank, self.rank);
    }

    pub fn try_read(&self) -> TryLockResult<Ordered<RwLockReadGuard<'_, T>>> {
        Ordered::try_result(self.lock.try_read(), self.rank)
    }

    pub fn try_write(&self) -> TryLockResult<Ordered<RwLockWriteGuard<'_, T>>> {
        Ordered::try_result(self.lock.try_write(), self.rank)
    }
}

/// The lock of [`LockRank::Connect`]. Its guard is the [`ConnectTurn`] that
/// a disconnect and a reorg ask for.
pub struct ConnectLock(OrderedMutex<()>);

/// Proof that this thread owns the tip: it holds the [`ConnectLock`]. What
/// needs the lock takes this by reference, so it cannot be called before the
/// lock is taken, and it does not take the lock again.
pub struct ConnectTurn<'a>(#[allow(dead_code)] Ordered<MutexGuard<'a, ()>>);

impl ConnectLock {
    pub(crate) const fn new() -> Self {
        Self(OrderedMutex::new(LockRank::Connect, ()))
    }

    /// The lock guards no data, so a panic under it does not spoil it.
    #[track_caller]
    pub fn lock(&self) -> ConnectTurn<'_> {
        ConnectTurn(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    #[cfg(all(debug_assertions, feature = "testutil"))]
    pub(crate) fn is_taken(&self) -> bool {
        matches!(self.0.try_lock(), Err(TryLockError::WouldBlock))
    }
}
