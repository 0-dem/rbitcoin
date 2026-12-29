//! A ver=3 key inside the enter band is re-seeded off the appender.
//! Esplora `/utxo` stops at `--utxos-limit`. Electrum `listunspent` of that
//! key stops at `--max-sh-creates`.

use rbitcoin_primitives::{Fk, Height};
use rbitcoin_query::testutil::FixtureChain;
use rbitcoin_query::{ChainView, TxApply};
use rbitcoin_store::scripthash_pages::ShHistoryStats;
use rbitcoin_store::scripthash_slabs::SH_MEGAKEY_MIN_FKS;
use rbitcoin_store::{script_hash, HeaderRecord, InputRecord, OutputRecord, TxRecord};

fn coinbase(
    h: u32,
    prev: Fk,
    parent_hash: Option<[u8; 32]>,
    script: Vec<u8>,
    n_out: u32,
) -> (HeaderRecord, TxApply) {
    let version = 1;
    let timestamp = h + 1;
    let bits = 0x207fffff;
    let nonce = h;
    let mut merkle = [0u8; 32];
    merkle[0..4].copy_from_slice(&h.to_le_bytes());
    merkle[4] = 0xab;
    let hash = match parent_hash {
        None => merkle,
        Some(ph) => {
            rbitcoin_store::block_header_hash(version, &ph, &merkle, timestamp, bits, nonce)
        }
    };
    let header = HeaderRecord {
        prev_fk: prev,
        version,
        timestamp,
        bits,
        nonce,
        merkle_root: merkle,
        hash,
        size: 0,
        weight: 0,
    };
    let mut txid = [0u8; 32];
    txid[0..4].copy_from_slice(&h.to_le_bytes());
    txid[31] = 0xcb;
    let outputs = (0..n_out)
        .map(|_| OutputRecord::unspent(1, script.clone()))
        .collect();
    let ta = TxApply {
        tx: TxRecord {
            txid,
            version: 1,
            locktime: 0,
            input_count: 1,
            output_count: n_out,
        },
        inputs: vec![InputRecord {
            prev_txid: [0u8; 32],
            parent: rbitcoin_store::InputParent::Coinbase,
            sequence: u32::MAX,
            script_sig: vec![h as u8],
            witness: vec![],
        }],
        outputs,
    };
    (header, ta)
}

fn connect_heights(q: &rbitcoin_query::Query, n: u32, pay: impl Fn(u32) -> (Vec<u8>, u32)) {
    let mut prev = Fk::NULL;
    let mut parent = None;
    for h in 0..n {
        let (script, n_out) = pay(h);
        let (header, ta) = coinbase(h, prev, parent, script, n_out);
        parent = Some(header.hash);
        prev = q.connect_block(Height(h), &header, &[ta]).unwrap();
    }
    q.apply_sh_pending().unwrap();
}

fn install_padded(q: &rbitcoin_query::Query, sh: &[u8; 32], live: &[Fk], funded: u32) {
    let mut rows = live.to_vec();
    rows.sort_by_key(|fk| fk.0);
    let mut next = rows
        .last()
        .map(|fk| fk.0)
        .unwrap_or(0)
        .saturating_add(1_000_000);
    while rows.len() < SH_MEGAKEY_MIN_FKS as usize {
        rows.push(Fk(next));
        next += 1;
    }
    let stats = ShHistoryStats {
        tx_count: rows.len() as u32,
        funded_txo_count: funded,
        funded_txo_sum: i64::from(funded),
        spent_txo_count: 0,
        spent_txo_sum: 0,
    };
    q.store
        .scripthash
        .install_history(sh, &rows, live.len() as u32, &stats, None)
        .unwrap();
}

fn fk_of(q: &rbitcoin_query::Query, h: u32) -> Fk {
    let mut txid = [0u8; 32];
    txid[0..4].copy_from_slice(&h.to_le_bytes());
    txid[31] = 0xcb;
    q.store.get_fk_by_txid_tip(&txid).unwrap().expect("txid")
}

#[test]
fn reseed_stamps_off_the_appender_after_the_query_returns() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-reseed");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let other = vec![0x52];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |h| {
        if h <= 1 {
            (script.clone(), 1)
        } else {
            (other.clone(), 1)
        }
    });
    assert_eq!(q.sh_indexed_through_height(), Some(7));
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    assert_eq!(
        q.store.scripthash.utxo_ckpt_height(&sh).unwrap(),
        u32::MAX,
        "install leaves the pack NONE"
    );
    let got = q.scripthash_listunspent(&sh).unwrap();
    assert_eq!(got.len(), 2, "the query answers before the worker");
    assert_eq!(
        q.store.scripthash.utxo_ckpt_height(&sh).unwrap(),
        u32::MAX,
        "listunspent does not walk the re-seed"
    );
    assert!(q.utxo_reseed_queued(&sh), "the touch queued a re-seed");
    assert!(q.run_utxo_ckpt_once().unwrap(), "one worker step");
    let pack = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    let mut want = vec![live[0].0, live[1].0];
    want.sort_unstable();
    let mut got_fks: Vec<u64> = pack.fks.iter().map(|fk| fk.0).collect();
    got_fks.sort_unstable();
    assert_eq!(got_fks, want);
    assert_eq!(q.store.scripthash.utxo_ckpt_height(&sh).unwrap(), 1);
    assert!(!q.run_utxo_ckpt_once().unwrap(), "the queue is empty");
}

/// A stamp that fails after the reserve marks the index degraded. The next
/// start rebuilds instead of refusing a dirty index with no marker.
#[test]
fn failed_utxo_stamp_marks_the_index_degraded() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-stamp-fail");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x54];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |_| (script.clone(), 1));
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    q.scripthash_listunspent(&sh).unwrap();
    assert!(q.utxo_reseed_queued(&sh));
    rbitcoin_store::scripthash::fail_next_utxo_publish();
    let err = q.run_utxo_ckpt_once().unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::Corrupt(_)),
        "the armed stamp fails: {err}"
    );
    assert!(
        q.sh_degraded(),
        "a failed stamp after the reserve marks the index degraded"
    );
    assert!(q.sh_degraded_marker_present());
    assert_eq!(q.store.scripthash.utxo_ckpt_height(&sh).unwrap(), u32::MAX);
}

/// A stamp that fails after the header names the pack must not free that
/// slab. The index is degraded, and the next reserve gets a different block.
#[test]
fn failed_utxo_stamp_clear_does_not_free_the_named_pack() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-stamp-clear");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x57];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |_| (script.clone(), 1));
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    q.scripthash_listunspent(&sh).unwrap();
    assert!(q.utxo_reseed_queued(&sh));
    rbitcoin_store::scripthash::fail_next_utxo_stamp_clear();
    let err = q.run_utxo_ckpt_once().unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::Corrupt(_)),
        "the armed stamp clear fails: {err}"
    );
    assert!(
        q.sh_degraded(),
        "a stamp that fails after naming the pack marks the index degraded"
    );
    assert!(q.sh_degraded_marker_present());
    let packed = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    assert_eq!(packed.ckpt_len, 2);
    let fks: Vec<u64> = packed.fks.iter().map(|fk| fk.0).collect();
    let again = q
        .store
        .scripthash
        .reserve_utxo_pack(&sh, &fks)
        .unwrap()
        .expect("a second pack of the same length");
    assert_ne!(
        again.off, packed.off,
        "the live header still names this slab"
    );
}

/// The checkpoint worker's reclaim failure marks the index degraded. A logged
/// error alone leaves the dirty file and no rebuild marker.
#[test]
fn failed_utxo_reclaim_on_the_worker_marks_the_index_degraded() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-reclaim-fail");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x55];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |h| {
        if h <= 1 {
            (script.clone(), 1)
        } else {
            (vec![0x56], 1)
        }
    });
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    q.scripthash_listunspent(&sh).unwrap();
    assert!(q.run_utxo_ckpt_once().unwrap());
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &[live[0].0], live[0].0, 1, 1)
        .unwrap();
    assert!(q
        .utxo_ckpt
        .try_push(&sh, rbitcoin_query::utxo_ckpt::UtxoCkptOp::Repack));
    rbitcoin_store::scripthash::fail_next_utxo_reclaim();
    let err = q.run_utxo_ckpt_once().unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::Corrupt(_)),
        "the armed reclaim fails: {err}"
    );
    assert!(
        q.sh_degraded(),
        "the worker marks the index degraded when a retired slab cannot be freed"
    );
    assert!(q.sh_degraded_marker_present());
}

#[test]
fn esplora_utxo_limit_is_not_the_electrum_create_cap() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-limit");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x53];
    let sh = script_hash(&script);
    connect_heights(&q, 1, |_| (script.clone(), 600));
    assert_eq!(q.sh_indexed_through_height(), Some(0));
    let live = fk_of(&q, 0);
    install_padded(&q, &sh, &[live], 600);
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    assert_eq!(q.utxos_limit(), 500);
    let refusal = q.utxo_serve_refusal(&sh, &view).unwrap().expect("http 400");
    assert!(
        refusal.contains("Too many unspent transaction outputs (>500)"),
        "{refusal}"
    );
    let coins = q.scripthash_listunspent(&sh).unwrap();
    assert_eq!(
        coins.len(),
        600,
        "Electrum listunspent of 600 UTXOs stays under --max-sh-creates"
    );
    q.set_max_sh_creates(100);
    let err = q.scripthash_listunspent(&sh).unwrap_err();
    assert!(
        matches!(
            err,
            rbitcoin_store::StoreError::ShCreatesCap { cap: 100, .. }
        ),
        "the Electrum cap is --max-sh-creates: {err}"
    );
    q.set_utxos_limit(10_000);
    let mut slot = None;
    let served = q
        .scripthash_confirmed_utxos(&sh, &mut slot, &view, false)
        .unwrap();
    assert_eq!(
        served.len(),
        600,
        "Esplora /utxo is not capped by --max-sh-creates"
    );
    q.set_utxos_limit(0);
    assert!(q.utxo_serve_refusal(&sh, &view).unwrap().is_none());
}

/// A dense `ver=3` key (`U * 4 >= N`) has no pack. Esplora still returns the
/// coins when `U` is inside `--utxos-limit`, including `0`. Electrum still
/// stops at `--max-sh-creates` against `U`. The walk does not read
/// `spent.body` when the header spent count is zero.
#[test]
fn dense_history_serves_under_the_esplora_limit() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-dense");
    let _keep = dir;
    q.set_spend_index(true);
    let n = 300u32;
    let script = vec![0x51];
    let sh = script_hash(&script);
    connect_heights(&q, n, |_| (script.clone(), 1));
    let rows: Vec<Fk> = (0..n).map(|h| fk_of(&q, h)).collect();
    q.store
        .scripthash
        .install_history(
            &sh,
            &rows,
            n,
            &ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: i64::from(n),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .unwrap();
    q.set_max_sh_creates(100);
    q.set_utxos_limit(0);
    q.set_heavy_sh_creates(50);
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    let mut slot = None;
    let served = q
        .scripthash_confirmed_utxos(&sh, &mut slot, &view, false)
        .unwrap();
    assert_eq!(served.len(), n as usize);
    let err = q.scripthash_listunspent(&sh).unwrap_err();
    assert!(
        matches!(
            err,
            rbitcoin_store::StoreError::ShCreatesCap { cap: 100, .. }
        ),
        "Electrum still caps dense U: {err}"
    );
}

/// A `ver=3` key with no pack is admitted on its create count. A spend-heavy
/// `tx_count` does not refuse it.
#[test]
fn none_key_listunspent_ignores_tx_count() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-none-admit");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let other = vec![0x52];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |h| {
        if h <= 1 {
            (script.clone(), 1)
        } else {
            (other.clone(), 1)
        }
    });
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    q.set_max_sh_creates(100);
    let coins = q.scripthash_listunspent(&sh).unwrap();
    assert_eq!(coins.len(), 2);
}

/// A covered checkpoint answers from the pack. The history `tx_count` is not
/// an admission, and a coin at or below `ckpt_fk` that the pack omitted stays
/// out.
#[test]
fn checkpoint_listunspent_uses_the_pack_not_the_history_cap() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-pack-read");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let other = vec![0x52];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |h| {
        if h <= 1 {
            (script.clone(), 1)
        } else {
            (other.clone(), 1)
        }
    });
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    assert_eq!(q.scripthash_listunspent(&sh).unwrap().len(), 2);
    assert!(q.run_utxo_ckpt_once().unwrap());
    q.set_max_sh_creates(10);
    let coins = q.scripthash_listunspent(&sh).unwrap();
    assert_eq!(coins.len(), 2, "a pack of 2 is under the Electrum cap");
    let packed = live[0].0.min(live[1].0);
    let ckpt_fk = live[0].0.max(live[1].0);
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &[packed], ckpt_fk, 1, 2)
        .unwrap();
    let coins = q.scripthash_listunspent(&sh).unwrap();
    assert_eq!(
        coins.len(),
        1,
        "a coin below ckpt_fk is only returned from the pack"
    );
    assert_eq!(coins[0].create_tx_fk.0, packed);
}

fn tx_at(h: u32, n: u8, script: Vec<u8>) -> TxApply {
    let mut txid = [0u8; 32];
    txid[0..4].copy_from_slice(&h.to_le_bytes());
    txid[30] = n;
    txid[31] = 0xcb;
    TxApply {
        tx: TxRecord {
            txid,
            version: 1,
            locktime: 0,
            input_count: 1,
            output_count: 1,
        },
        inputs: vec![InputRecord {
            prev_txid: [0u8; 32],
            parent: rbitcoin_store::InputParent::Coinbase,
            sequence: u32::MAX,
            script_sig: vec![h as u8, n],
            witness: vec![],
        }],
        outputs: vec![OutputRecord::unspent(1, script)],
    }
}

fn fk_of_n(q: &rbitcoin_query::Query, h: u32, n: u8) -> Fk {
    let mut txid = [0u8; 32];
    txid[0..4].copy_from_slice(&h.to_le_bytes());
    txid[30] = n;
    txid[31] = 0xcb;
    q.store.get_fk_by_txid_tip(&txid).unwrap().expect("txid")
}

/// One more paying block after a short checkpoint queues compact, and one
/// worker step moves the checkpoint height up to the lag pin.
#[test]
fn compact_advances_the_checkpoint_off_the_appender() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-compact");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let other = vec![0x52];
    let sh = script_hash(&script);
    let mut prev = Fk::NULL;
    let mut parent = None;
    for h in [0u32, 1] {
        let (header, ta) = coinbase(h, prev, parent, script.clone(), 1);
        parent = Some(header.hash);
        prev = q.connect_block(Height(h), &header, &[ta]).unwrap();
    }
    let fillers = (SH_MEGAKEY_MIN_FKS - 2) as u8;
    let txs: Vec<TxApply> = (0..fillers).map(|n| tx_at(2, n, other.clone())).collect();
    let (header, _) = coinbase(2, prev, parent, other.clone(), 1);
    parent = Some(header.hash);
    prev = q.connect_block(Height(2), &header, &txs).unwrap();
    for h in 3..8 {
        let (header, ta) = coinbase(h, prev, parent, other.clone(), 1);
        parent = Some(header.hash);
        prev = q.connect_block(Height(h), &header, &[ta]).unwrap();
    }
    q.apply_sh_pending().unwrap();
    assert_eq!(q.sh_indexed_through_height(), Some(7));
    let mut rows = vec![fk_of_n(&q, 0, 0), fk_of_n(&q, 1, 0)];
    rows.extend((0..fillers).map(|n| fk_of_n(&q, 2, n)));
    rows.sort_by_key(|fk| fk.0);
    let stats = ShHistoryStats {
        tx_count: rows.len() as u32,
        funded_txo_count: 2,
        funded_txo_sum: 2,
        spent_txo_count: 0,
        spent_txo_sum: 0,
    };
    q.store
        .scripthash
        .install_history(&sh, &rows, 2, &stats, None)
        .unwrap();
    assert_eq!(q.scripthash_listunspent(&sh).unwrap().len(), 2);
    assert!(q.run_utxo_ckpt_once().unwrap());
    assert_eq!(q.store.scripthash.utxo_ckpt_height(&sh).unwrap(), 1);
    let (header, ta) = coinbase(8, prev, parent, script.clone(), 1);
    q.connect_block(Height(8), &header, &[ta]).unwrap();
    q.apply_sh_pending().unwrap();
    assert!(
        q.utxo_ckpt_queued(&sh, rbitcoin_query::utxo_ckpt::UtxoCkptOp::Compact),
        "the block that pushes D to the floor queues compact"
    );
    assert!(q.run_utxo_ckpt_once().unwrap());
    assert_eq!(
        q.store.scripthash.utxo_ckpt_height(&sh).unwrap(),
        2,
        "the worker pin is tip minus the reorg lag"
    );
}

/// A checkpoint page word that is not a history page is served once from the
/// history walk, then the worker rewrites only that word.
#[test]
fn repack_repairs_a_stale_page_word_without_rewriting_the_pack() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-repack");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let other = vec![0x52];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |h| {
        if h <= 1 {
            (script.clone(), 1)
        } else {
            (other.clone(), 1)
        }
    });
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    assert_eq!(q.scripthash_listunspent(&sh).unwrap().len(), 2);
    assert!(q.run_utxo_ckpt_once().unwrap());
    let before = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    q.store.scripthash.set_utxo_ckpt_page(&sh, 1).unwrap();
    let coins = q.scripthash_listunspent(&sh).unwrap();
    assert_eq!(
        coins.len(),
        2,
        "a stale page falls back to the history walk"
    );
    assert!(
        q.utxo_ckpt_queued(&sh, rbitcoin_query::utxo_ckpt::UtxoCkptOp::Repack),
        "the fallback queues repack"
    );
    assert!(q.run_utxo_ckpt_once().unwrap());
    let after = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    assert_eq!(after.pack8, before.pack8);
    assert_eq!(after.fks, before.fks);
    assert_eq!(
        q.store.scripthash.utxo_ckpt_stamp(&sh).unwrap().page,
        0,
        "ckpt_fk is on the last page, so the page word is 0"
    );
}

fn view_at(q: &rbitcoin_query::Query, h: u32) -> ChainView {
    let header_fk = q.store.confirmed.get(Height(h)).unwrap().expect("header");
    let header = q.store.get_header(header_fk).unwrap();
    ChainView {
        height: Height(h),
        hash: header.hash,
        header_fk,
    }
}

/// `?asof=` between the checkpoint and the watermark still omits a coin the
/// pack left out. The history walk would have returned it.
#[test]
fn checkpoint_asof_below_the_watermark_uses_the_pack() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-asof-pack");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let other = vec![0x52];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |h| {
        if h <= 1 {
            (script.clone(), 1)
        } else {
            (other.clone(), 1)
        }
    });
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    let packed = live[0].0.min(live[1].0);
    let ckpt_fk = live[0].0.max(live[1].0);
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &[packed], ckpt_fk, 1, 2)
        .unwrap();
    assert_eq!(q.sh_indexed_through_height(), Some(7));
    let coins = q.scripthash_listunspent_in(&sh, &view_at(&q, 4)).unwrap();
    assert_eq!(coins.len(), 1, "asof above the checkpoint reads the pack");
    assert_eq!(coins[0].create_tx_fk.0, packed);
}

/// A create confirmed above the history watermark is still unspent. The pack
/// and the durable tail do not name it yet.
#[test]
fn checkpoint_listunspent_includes_a_create_above_the_watermark() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-gap-create");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let other = vec![0x52];
    let sh = script_hash(&script);
    let mut prev = Fk::NULL;
    let mut parent = None;
    for h in [0u32, 1] {
        let (header, ta) = coinbase(h, prev, parent, script.clone(), 1);
        parent = Some(header.hash);
        prev = q.connect_block(Height(h), &header, &[ta]).unwrap();
    }
    let fillers = (SH_MEGAKEY_MIN_FKS - 2) as u8;
    let txs: Vec<TxApply> = (0..fillers).map(|n| tx_at(2, n, other.clone())).collect();
    let (header, _) = coinbase(2, prev, parent, other.clone(), 1);
    parent = Some(header.hash);
    prev = q.connect_block(Height(2), &header, &txs).unwrap();
    let (header, ta) = coinbase(3, prev, parent, script.clone(), 1);
    q.connect_block(Height(3), &header, &[ta]).unwrap();
    q.apply_sh_pending().unwrap();
    let mut rows = vec![fk_of(&q, 0), fk_of(&q, 1)];
    rows.extend((0..fillers).map(|n| fk_of_n(&q, 2, n)));
    rows.sort_by_key(|fk| fk.0);
    let stats = ShHistoryStats {
        tx_count: rows.len() as u32,
        funded_txo_count: 2,
        funded_txo_sum: 2,
        spent_txo_count: 0,
        spent_txo_sum: 0,
    };
    q.store
        .scripthash
        .install_history(&sh, &rows, 2, &stats, None)
        .unwrap();
    let ckpt_fk = rows[1].0;
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &[fk_of(&q, 0).0, fk_of(&q, 1).0], ckpt_fk, 1, 2)
        .unwrap();
    q.set_sh_indexed_through_height(Some(2));
    let gap = fk_of(&q, 3);
    assert!(
        !q.store.scripthash.create_fks(&sh).unwrap().contains(&gap),
        "the gap create is not on the history list"
    );
    let coins = q.scripthash_listunspent_in(&sh, &view_at(&q, 3)).unwrap();
    assert!(
        coins.iter().any(|coin| coin.create_tx_fk == gap),
        "listunspent folds the create confirmed above the watermark"
    );
    assert_eq!(coins.len(), 3);
}

/// The slot is named by the allocator header, and `scripthash.dirty` is set,
/// before any pack byte is written. The payload write runs while the caller
/// holds `sh.appender`, so that write cannot be taking the same lock.
#[test]
fn reserve_marks_dirty_before_the_pack_bytes() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-reserve");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let sh = script_hash(&script);
    connect_heights(&q, 2, |_| (script.clone(), 1));
    let mut live = [fk_of(&q, 0).0, fk_of(&q, 1).0];
    live.sort_unstable();
    install_padded(
        &q,
        &sh,
        &[
            rbitcoin_primitives::Fk(live[0]),
            rbitcoin_primitives::Fk(live[1]),
        ],
        2,
    );
    let _appender = q.sh.appender.lock().unwrap();
    let slot = q
        .store
        .scripthash
        .reserve_utxo_pack(&sh, &live)
        .unwrap()
        .expect("two fks reserve a body slab");
    assert!(
        rbitcoin_store::scripthash::sh_dirty_marked(&q.store.scripthash.store_dir),
        "reserve sets scripthash.dirty"
    );
    let (_, home) = q.store.scripthash.locate_head(&sh).unwrap().unwrap();
    let kh = rbitcoin_store::scripthash::KeyHome::from(home);
    let body = q.store.scripthash.body_for(&sh, kh);
    let mut raw = vec![0u8; rbitcoin_store::scripthash_layout::slab_bytes(slot.class) as usize];
    body.read_at(slot.off, &mut raw).unwrap();
    let mut packed = vec![0u8; raw.len()];
    let n = rbitcoin_store::scripthash_slabs::encode_slab_payload_into(&mut packed, &live).unwrap();
    assert_ne!(
        &raw[..n],
        &packed[..n],
        "reserve has not written the pack bytes"
    );
    let (hdr, _) = rbitcoin_store::scripthash::read_alloc_header(body).unwrap();
    assert!(
        hdr.bump >= slot.off + raw.len() as u64,
        "the synced allocator header covers the slot"
    );
    assert_eq!(
        q.store.scripthash.utxo_ckpt_height(&sh).unwrap(),
        u32::MAX,
        "reserve does not publish the header"
    );
    drop(_appender);
    let _appender = q.sh.appender.lock().unwrap();
    q.store
        .scripthash
        .write_reserved_utxo(&sh, &slot, &live)
        .unwrap();
    drop(_appender);
    let (_, home) = q.store.scripthash.locate_head(&sh).unwrap().unwrap();
    let kh = rbitcoin_store::scripthash::KeyHome::from(home);
    let body = q.store.scripthash.body_for(&sh, kh);
    assert_eq!(
        q.store
            .scripthash
            .read_slab(body, slot.class, slot.off)
            .unwrap(),
        vec![Fk(live[0]), Fk(live[1])],
        "the payload write filled the reserved slot"
    );
    assert!(
        rbitcoin_store::scripthash::sh_dirty_marked(&q.store.scripthash.store_dir),
        "the payload write leaves the reserve mark"
    );
    q.store
        .scripthash
        .publish_reserved_utxo(
            &sh,
            &rbitcoin_store::scripthash::utxo_install_ckpt(Some(&slot), &live, live[1], 1, 2)
                .unwrap(),
            0,
        )
        .unwrap();
    let packed = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    assert_eq!(packed.fks, vec![Fk(live[0]), Fk(live[1])]);
    assert!(
        !rbitcoin_store::scripthash::sh_dirty_marked(&q.store.scripthash.store_dir),
        "publish clears scripthash.dirty"
    );
}

/// A reader that took its guard before the publish can still decode the
/// previous slab. That slab joins the freelist only after the guard's epoch
/// is empty.
#[test]
fn replaced_slab_stays_until_its_epoch_is_empty() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-epoch");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let sh = script_hash(&script);
    connect_heights(&q, 2, |_| (script.clone(), 1));
    let mut live = [fk_of(&q, 0).0, fk_of(&q, 1).0];
    live.sort_unstable();
    install_padded(
        &q,
        &sh,
        &[
            rbitcoin_primitives::Fk(live[0]),
            rbitcoin_primitives::Fk(live[1]),
        ],
        2,
    );
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &live, live[1], 1, 2)
        .unwrap();
    let old = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    let class = old.class.expect("two fks are a body slab");
    assert!(!old.side_file);
    let guard = q.sh_read_enter().expect("a history reader is admitted");
    let second = [live[0], live[1].saturating_add(1)];
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &second, live[1], 1, 2)
        .unwrap();
    let (_, home) = q.store.scripthash.locate_head(&sh).unwrap().unwrap();
    let kh = rbitcoin_store::scripthash::KeyHome::from(home);
    let body = q.store.scripthash.body_for(&sh, kh);
    assert_eq!(
        q.store.scripthash.read_slab(body, class, old.off).unwrap(),
        old.fks,
        "the previous slab is still the packed fks"
    );
    q.finish_utxo_slab_retirement().unwrap();
    {
        let alloc = q.store.scripthash.alloc_for(&sh, kh).lock().unwrap();
        assert_ne!(
            alloc.free_head[class as usize], old.off,
            "a live reader keeps the old slab off the freelist"
        );
    }
    drop(guard);
    q.finish_utxo_slab_retirement().unwrap();
    let alloc = q.store.scripthash.alloc_for(&sh, kh).lock().unwrap();
    assert_eq!(
        alloc.free_head[class as usize], old.off,
        "the empty epoch reclaims the slab"
    );
    let live_pack = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    assert_eq!(
        live_pack.fks,
        vec![
            rbitcoin_primitives::Fk(second[0]),
            rbitcoin_primitives::Fk(second[1])
        ]
    );
    assert_ne!(live_pack.off, old.off);
}

/// A packed key whose `tx_count` exceeds `--max-sh-creates` is still served
/// when the create count does not. A stale page word and a checkpoint fk of 0
/// both read the pack plus the tail. A watermark that replays rows already on
/// the list does not apply the create cap to that shortcut.
#[test]
fn packed_key_serves_on_the_create_count_when_the_page_is_stale() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-stale-cap");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let other = vec![0x52];
    let sh = script_hash(&script);
    connect_heights(&q, 8, |h| {
        if h <= 1 {
            (script.clone(), 1)
        } else {
            (other.clone(), 1)
        }
    });
    let live = [fk_of(&q, 0), fk_of(&q, 1)];
    install_padded(&q, &sh, &live, 2);
    let mut pack = [live[0].0, live[1].0];
    pack.sort_unstable();
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &pack, pack[1], 1, 2)
        .unwrap();
    q.set_max_sh_creates(10);
    q.store.scripthash.set_utxo_ckpt_page(&sh, 1).unwrap();
    let coins = q.scripthash_listunspent(&sh).unwrap();
    assert_eq!(coins.len(), 2, "a stale page still serves the pack");
    assert!(
        q.utxo_ckpt_queued(&sh, rbitcoin_query::utxo_ckpt::UtxoCkptOp::Repack),
        "the stale page queues repack"
    );

    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &pack, 0, 1, 2)
        .unwrap();
    let coins = q.scripthash_listunspent(&sh).unwrap();
    assert_eq!(
        coins.len(),
        2,
        "ckpt_fk 0 still serves the pack and the tail"
    );

    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &pack, pack[1], 1, 2)
        .unwrap();
    q.set_sh_indexed_through_height(Some(0));
    let coins = q.scripthash_listunspent_in(&sh, &view_at(&q, 7)).unwrap();
    assert_eq!(
        coins.len(),
        2,
        "a replaying watermark does not refuse the covered shortcut"
    );
}

/// A clean stop tags and reclaims a pack the header stopped naming.
#[test]
fn shutdown_reclaims_a_retired_pack_when_no_reader_remains() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-shutdown");
    let _keep = dir;
    q.set_spend_index(true);
    let script = vec![0x51];
    let sh = script_hash(&script);
    connect_heights(&q, 2, |_| (script.clone(), 1));
    let mut live = [fk_of(&q, 0).0, fk_of(&q, 1).0];
    live.sort_unstable();
    install_padded(
        &q,
        &sh,
        &[
            rbitcoin_primitives::Fk(live[0]),
            rbitcoin_primitives::Fk(live[1]),
        ],
        2,
    );
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &live, live[1], 1, 2)
        .unwrap();
    let old = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    let class = old.class.expect("two fks are a body slab");
    let second = [live[0], live[1].saturating_add(1)];
    q.store
        .scripthash
        .replace_utxo_checkpoint(&sh, &second, live[1], 1, 2)
        .unwrap();
    q.flush_for_shutdown().unwrap();
    let (_, home) = q.store.scripthash.locate_head(&sh).unwrap().unwrap();
    let kh = rbitcoin_store::scripthash::KeyHome::from(home);
    let alloc = q.store.scripthash.alloc_for(&sh, kh).lock().unwrap();
    assert_eq!(
        alloc.free_head[class as usize], old.off,
        "shutdown drains the retirement list"
    );
}
