//! One reply from the chain and the pool, while the tip moves.

use bitcoin::hashes::Hash;
use bitcoin::{OutPoint, Txid};
use rbitcoin_net::{
    joined_read, joined_read_at, joined_read_once, HoldWait, JoinedRead, MempoolHub, ReadRefused,
};
use rbitcoin_primitives::{Fk, Height};
use rbitcoin_query::testutil::{
    fixture_header, fixture_pay, tiny_query_labeled, FixtureChain as _,
};
use rbitcoin_query::{ChainViewKind, Query, TxApply};
use rbitcoin_store::StoreError;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn block(h: u32, salt: u32) -> TxApply {
    fixture_pay(1000 * salt + h, &[0x51])
}

/// Connect block `h`, marked by `salt`, on the tip.
fn connect(q: &Query, h: u32, salt: u32) {
    let prev = (h > 0).then(|| q.header_at_height(Height(h - 1)).unwrap().unwrap());
    let (prev_fk, prev_hash) = prev.map_or((Fk::NULL, None), |(fk, rec)| (fk, Some(rec.hash)));
    let txs = [block(h, salt)];
    let header = fixture_header(h, salt, prev_fk, prev_hash, &txs);
    q.connect_block(Height(h), &header, &txs).unwrap();
}

/// Where a wallet finds `txid`: its height, or the pool.
fn find(read: &JoinedRead<'_>, txid: &Txid) -> Option<Option<u32>> {
    let tip = read.pin(ChainViewKind::Tip).unwrap().unwrap().height.0;
    let stored = read
        .query()
        .tx_fk_height_by_txid_at(&txid.to_byte_array(), tip);
    match stored.unwrap() {
        Some((_, height)) => Some(Some(height)),
        None => read.pool_holds(txid).then_some(None),
    }
}

/// A transaction that a block confirms after the read pinned its view, and
/// that has left the pool by the time the read looks there, is in neither
/// place. The read is run again on a new sample and a new pin, and finds it.
/// A chain that moves under every attempt, a hold that outlasts the wait, and
/// a named block that leaves the chain are refused. What a read finds stands
/// during a hold, and a read that leaves the pool out does not wait for one.
#[test]
fn a_joined_read_across_a_tip_move_is_run_again_or_refused() {
    let (dir, q) = tiny_query_labeled("joined-read");
    connect(&q, 0, 1);
    connect(&q, 1, 1);
    let q = Arc::new(q);
    let mp = MempoolHub::open(dir.join("mp"), Arc::clone(&q)).unwrap();
    let id = |h, salt| Txid::from_byte_array(block(h, salt).tx.txid);
    let bump = |f: &dyn Fn()| {
        let hold = mp.template_hold();
        f();
        drop(hold);
    };

    // A connect between the pin and the pool: one more attempt answers.
    let mut runs = 0;
    let found = joined_read(&q, Some(&mp), |read| {
        runs += 1;
        read.pin(ChainViewKind::Tip).unwrap();
        if runs == 1 {
            bump(&|| connect(&q, 2, 1));
        }
        (find(read, &id(2, 1)), read.view().unwrap().height.0)
    });
    assert_eq!(found.unwrap(), (Some(Some(2)), 2));
    assert_eq!(runs, 2);

    // A replaced tip ends the view even when nothing was missed.
    let mut runs = 0;
    let tip = joined_read(&q, Some(&mp), |read| {
        runs += 1;
        let view = read.pin(ChainViewKind::Tip).unwrap().unwrap();
        if runs == 1 {
            q.disconnect_tip().unwrap();
            connect(&q, 2, 2);
        }
        view.hash
    });
    assert_eq!(tip.unwrap(), q.pin_chain_view().unwrap().unwrap().hash);
    assert_eq!(runs, 2);

    // The tip moves under every attempt.
    let mut runs = 0;
    let op = OutPoint::new(id(1, 1), 0);
    let moving = joined_read(&q, Some(&mp), |read| {
        runs += 1;
        bump(&|| {});
        read.pool_spender(&op)
    });
    assert!(matches!(moving, Err(StoreError::Stale(_))), "{moving:?}");
    assert_eq!(runs, 8);

    // A hold that outlasts the wait: a miss is refused after one attempt, a
    // find stands. Without the pool nothing waits.
    mp.set_settle_wait_max(Duration::ZERO);
    mp.set_coin_settle_wait_max(Duration::ZERO);
    let hold = mp.template_hold();
    let mut runs = 0;
    let gone = joined_read(&q, Some(&mp), |read| {
        runs += 1;
        find(read, &id(9, 9))
    });
    assert!(matches!(gone, Err(StoreError::Stale(_))), "{gone:?}");
    assert_eq!(runs, 1);
    let stands = joined_read(&q, Some(&mp), |read| find(read, &id(1, 1)));
    assert_eq!(stands.unwrap(), Some(Some(1)));
    for wait in [HoldWait::Never, HoldWait::Coins(Instant::now())] {
        let out = joined_read_once(&q, Some(&mp), wait, |_| panic!("ran on a held pool"));
        assert!(matches!(out, Err(ReadRefused::Held)), "{wait:?}: {out:?}");
    }
    mp.set_settle_wait_max(Duration::from_secs(60));
    let t0 = Instant::now();
    let alone = joined_read(&q, None, |read| find(read, &id(9, 9)));
    assert_eq!(alone.unwrap(), None);

    // A named block: no pool, no wait, and refused once it is off the chain.
    let named = q.pin_chain_view().unwrap().unwrap();
    let at = joined_read_at(&q, named, |read| {
        assert!(read.is_at_block());
        find(read, &id(9, 9))
    });
    assert_eq!(at.unwrap(), None);
    assert!(t0.elapsed() < Duration::from_secs(30));
    drop(hold);
    let left = joined_read_at(&q, named, |_| q.disconnect_tip().unwrap());
    assert!(matches!(left, Err(ReadRefused::Moved)), "{left:?}");
}
