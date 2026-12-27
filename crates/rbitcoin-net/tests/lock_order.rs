//! The order of the main locks ([`LockRank`]) on the locks that have it.

use bitcoin::hashes::Hash;
use rbitcoin_net::chain::tiny_regtest_hub_labeled;
use rbitcoin_net::lock_order::{LockRank, OrderedMutex};
use rbitcoin_net::tx_relay::MempoolHub;
use rbitcoin_net::{off_pool, tip_accept};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

/// The panic of `f`, which must not wait for the lock.
#[track_caller]
fn refused(f: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("refused");
    *payload.downcast::<String>().expect("a message")
}

/// The three deadlocks this order comes from, each on one thread with nobody
/// to race, so a broken order does not need the losing schedule to show:
/// `invalidateblock` took the template lock and then `connect_lock`
/// (#2941), a connect waited for `rbtc-off-pool` while it held the template
/// lock (#2784), and one thread read a lock twice (#2911). The right order
/// goes through, and a refusal leaves nothing held.
#[test]
fn a_main_lock_out_of_order_is_refused_without_a_race() {
    let (dir, hub) = tiny_regtest_hub_labeled("lock-order");
    let hub = hub.into_arc();
    let mp = MempoolHub::open(dir.join("mp"), Arc::clone(&hub.query)).unwrap();
    let shared = OrderedMutex::new(LockRank::Coordinator, ());
    let txid = bitcoin::Txid::from_byte_array([1; 32]);
    fn on_off_pool<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(off_pool(job))
    }

    let in_order = || {
        let _rewind = hub.header_rewind.lock().unwrap();
        let shared = shared.lock().unwrap();
        // The coordinator waits for a rewind on tip-accept.
        assert_eq!(tip_accept::run_on_tip_accept(|| 7), 7);
        let turn = hub.connect_lock.lock();
        // A connect promotes orphans there after its template hold.
        assert_eq!(on_off_pool(|| 7), 7);
        let hold = mp.template_hold();
        // A reorg's inner holds do not lock again.
        drop(mp.template_hold());
        let pool = mp.lock_read();
        // Dropped in any order.
        drop((shared, turn, hold));
        drop(pool);
    };
    in_order();

    {
        let _hold = mp.template_hold();
        let msg = refused(|| drop(hub.connect_lock.lock()));
        assert!(
            msg.contains("Connect waited for while this thread is at TemplatePrev"),
            "{msg}"
        );
        let msg = refused(|| on_off_pool(|| ()));
        assert!(msg.contains("rbtc-off-pool"), "{msg}");
        refused(|| assert!(mp.template_prev().is_none()));
    }
    {
        let _pool = mp.lock_read();
        refused(|| drop(mp.lock_read()));
        refused(|| drop(mp.lock_write()));
        refused(|| mp.note_template_prev([1; 32]));
        // These try first and then wait. Nobody has the lock here.
        refused(|| assert!(mp.template_prev().is_none()));
        refused(|| drop(mp.isolated_tx_to_send(&txid)));
        refused(|| assert!(mp.orphan_write(|_| ()).is_none()));
        // A try does not wait. What it took is held.
        let again = mp.inner.try_read().unwrap();
        drop(again);
        refused(|| drop(hub.connect_lock.lock()));
        // Another thread holds nothing.
        std::thread::scope(|s| s.spawn(|| drop(hub.connect_lock.lock())).join().unwrap());
    }
    {
        let _turn = hub.connect_lock.lock();
        refused(|| drop(hub.connect_lock.lock()));
        refused(|| drop(shared.lock()));
        refused(|| tip_accept::run_on_tip_accept(|| ()));
        refused(tip_accept::wait_idle);
    }
    {
        let _shared = shared.lock().unwrap();
        refused(|| drop(hub.header_rewind.lock()));
        refused(|| drop(shared.lock()));
    }
    // What a worker's caller may hold, no job of that worker takes.
    let job_hub = Arc::clone(&hub);
    refused(|| on_off_pool(move || drop(job_hub.connect_lock.lock())));
    refused(|| on_off_pool(tip_accept::wait_idle));
    refused(|| tip_accept::run_on_tip_accept(|| drop(shared.lock())));

    in_order();
}
