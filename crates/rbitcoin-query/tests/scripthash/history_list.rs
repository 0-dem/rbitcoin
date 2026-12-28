//! A promoted scripthash reads chain stats from its last-page header and a
//! page from the history list. A create-only key still joins and still stops
//! at `--max-sh-creates`.

use rbitcoin_primitives::{Fk, Height};
use rbitcoin_query::scripthash::{HistoryFilter, HistoryOrder};
use rbitcoin_query::testutil::FixtureChain;
use rbitcoin_query::TxApply;
use rbitcoin_store::scripthash_pages::ShHistoryStats;
use rbitcoin_store::scripthash_slabs::SH_MEGAKEY_MIN_FKS;
use rbitcoin_store::{script_hash, HeaderRecord, InputRecord, OutputRecord, TxRecord};

fn coinbase(
    h: u32,
    prev: Fk,
    parent_hash: Option<[u8; 32]>,
    script: Vec<u8>,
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
    let ta = TxApply {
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
            script_sig: vec![h as u8],
            witness: vec![],
        }],
        outputs: vec![OutputRecord::unspent(50_0000_0000, script)],
    };
    (header, ta)
}

fn script_at(h: u32, script_a: &[u8], script_b: &[u8]) -> Vec<u8> {
    if h == 0 || h == 3 {
        script_a.to_vec()
    } else {
        script_b.to_vec()
    }
}

/// Heights 0 and 3 pay A. Heights 1 and 2 pay B, so B stays over the cap.
struct Connected {
    sh_a: [u8; 32],
    sh_b: [u8; 32],
    txid_old: [u8; 32],
    txid_new: [u8; 32],
    txid_mid: [u8; 32],
}

fn connect_pair(q: &rbitcoin_query::Query) -> Connected {
    let script_a = vec![0x51];
    let script_b = vec![0x52];
    let sh_a = script_hash(&script_a);
    let sh_b = script_hash(&script_b);
    let mut prev = Fk::NULL;
    let mut parent = None;
    let mut txid_old = [0u8; 32];
    let mut txid_mid = [0u8; 32];
    let mut txid_new = [0u8; 32];
    for h in 0..4u32 {
        let (header, ta) = coinbase(h, prev, parent, script_at(h, &script_a, &script_b));
        if h == 0 {
            txid_old = ta.tx.txid;
        }
        if h == 1 {
            txid_mid = ta.tx.txid;
        }
        if h == 3 {
            txid_new = ta.tx.txid;
        }
        parent = Some(header.hash);
        prev = q.connect_block(Height(h), &header, &[ta]).unwrap();
    }
    q.apply_sh_pending().unwrap();
    Connected {
        sh_a,
        sh_b,
        txid_old,
        txid_new,
        txid_mid,
    }
}

fn install_pair(
    q: &rbitcoin_query::Query,
    sh_a: &[u8; 32],
    txid_old: [u8; 32],
    txid_new: [u8; 32],
) {
    let older = q
        .store
        .get_fk_by_txid_tip(&txid_old)
        .unwrap()
        .expect("older coinbase");
    let newer = q
        .store
        .get_fk_by_txid_tip(&txid_new)
        .unwrap()
        .expect("newer coinbase");
    assert!(older.0 < newer.0, "chain order is fk order");
    let mut rows = vec![older, newer];
    let mut next = newer.0.saturating_add(1_000_000);
    while rows.len() < SH_MEGAKEY_MIN_FKS as usize {
        rows.push(Fk(next));
        next += 1;
    }
    let coin = 50_0000_0000i64;
    let stats = ShHistoryStats {
        tx_count: rows.len() as u32,
        funded_txo_count: 2,
        funded_txo_sum: coin * 2,
        spent_txo_count: 0,
        spent_txo_sum: 0,
    };
    q.store
        .scripthash
        .install_history(sh_a, &rows, rows.len() as u32, &stats)
        .unwrap();
    let got = q.scripthash_chain_stats(sh_a).unwrap();
    assert_eq!(got.tx_count, stats.tx_count);
    assert_eq!(got.funded_txo_count, 2);
    assert_eq!(got.funded_txo_sum, coin * 2);
    assert_eq!(got.spent_txo_count, 0);
    assert_eq!(got.spent_txo_sum, 0);
    assert_eq!(q.scripthash_balance(sh_a).unwrap().confirmed, coin * 2);
}

fn one_row(q: &rbitcoin_query::Query, sh: &[u8; 32], filter: &HistoryFilter) -> [u8; 32] {
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    let page = q.scripthash_history_filtered_in(sh, filter, &view).unwrap();
    assert_eq!(page.rows.len(), 1, "cursor missing {}", page.cursor_missing);
    assert!(!page.cursor_missing);
    page.rows[0].txid
}

fn assert_pages(
    q: &rbitcoin_query::Query,
    sh_a: &[u8; 32],
    txid_old: [u8; 32],
    txid_new: [u8; 32],
    txid_mid: [u8; 32],
) {
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    let newest = HistoryFilter {
        limit: Some(1),
        order: HistoryOrder::NewestFirst,
        ..HistoryFilter::open()
    };
    let summed = q
        .scripthash_history_summary_filtered_in(sh_a, &newest, &view)
        .expect("history page skips the create cap")
        .rows;
    assert_eq!(summed.len(), 1);
    assert_eq!(summed[0].txid, txid_new);
    assert_eq!(summed[0].value, 50_0000_0000);
    assert_eq!(one_row(q, sh_a, &newest), txid_new);
    let oldest = HistoryFilter {
        limit: Some(1),
        order: HistoryOrder::HeightAsc,
        ..HistoryFilter::open()
    };
    assert_eq!(one_row(q, sh_a, &oldest), txid_old);
    let after_new = HistoryFilter {
        after_txid: Some(txid_new),
        ..newest.clone()
    };
    assert_eq!(one_row(q, sh_a, &after_new), txid_old);
    let done = q
        .scripthash_history_filtered_in(
            sh_a,
            &HistoryFilter {
                after_txid: Some(txid_old),
                ..newest.clone()
            },
            &view,
        )
        .unwrap();
    assert!(done.rows.is_empty(), "the oldest cursor ends the walk");
    assert!(!done.cursor_missing);
    let window = HistoryFilter {
        from_height: 3,
        limit: Some(10),
        order: HistoryOrder::HeightAsc,
        ..HistoryFilter::open()
    };
    assert_eq!(one_row(q, sh_a, &window), txid_new);
    let foreign = HistoryFilter {
        after_txid: Some(txid_mid),
        after_absent_keeps_older: true,
        ..newest.clone()
    };
    let foreign_page = q
        .scripthash_history_filtered_in(sh_a, &foreign, &view)
        .unwrap();
    assert!(
        foreign_page.cursor_missing,
        "the cursor is on the other script"
    );
    assert_eq!(foreign_page.rows.len(), 1);
    assert_eq!(foreign_page.rows[0].txid, txid_old);
    let missing = q
        .scripthash_history_filtered_in(
            sh_a,
            &HistoryFilter {
                after_txid: Some([0x11; 32]),
                ..newest
            },
            &view,
        )
        .unwrap();
    assert!(missing.rows.is_empty());
    assert!(missing.cursor_missing);
}

fn assert_still_capped(q: &rbitcoin_query::Query, sh_a: &[u8; 32], sh_b: &[u8; 32]) {
    let err = q.scripthash_listunspent(sh_a).unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::ShCreatesCap { creates, cap: 1 } if creates > 1),
        "listunspent of a history key still stops at the cap: {err}"
    );
    let err = q.scripthash_history(sh_a).unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::ShCreatesCap { creates, cap: 1 } if creates > 1),
        "an unpaged history dump still stops at the cap: {err}"
    );
    let err = q.scripthash_chain_stats(sh_b).unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::ShCreatesCap { .. }),
        "a create-only key still joins and still stops at the cap: {err}"
    );
}

#[test]
fn history_list_serves_stats_and_a_page_without_the_create_cap() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-read");
    let _keep = dir;
    q.set_spend_index(true);
    let chain = connect_pair(&q);
    install_pair(&q, &chain.sh_a, chain.txid_old, chain.txid_new);
    let (_fk, ancestor) = q.header_at_height(Height(1)).unwrap().expect("height 1");
    let ancestor = q
        .pin_sh_chain_view_at(&ancestor.hash)
        .unwrap()
        .expect("ancestor view");
    let at_one = q.scripthash_chain_stats_in(&chain.sh_a, &ancestor).unwrap();
    assert_eq!(at_one.tx_count, 1);
    assert_eq!(at_one.funded_txo_count, 1);
    assert_eq!(at_one.funded_txo_sum, 50_0000_0000);
    assert_eq!(
        q.scripthash_balance_in(&chain.sh_a, &ancestor)
            .unwrap()
            .confirmed,
        50_0000_0000
    );
    q.set_max_sh_creates(1);
    assert_pages(
        &q,
        &chain.sh_a,
        chain.txid_old,
        chain.txid_new,
        chain.txid_mid,
    );
    assert_still_capped(&q, &chain.sh_a, &chain.sh_b);
}

fn pad_history(real: &[Fk]) -> Vec<Fk> {
    let mut rows = real.to_vec();
    let mut next = real
        .last()
        .map(|fk| fk.0)
        .unwrap_or(0)
        .saturating_add(1_000_000);
    while rows.len() < SH_MEGAKEY_MIN_FKS as usize {
        rows.push(Fk(next));
        next += 1;
    }
    rows
}

#[test]
fn history_list_nets_a_spend_and_streams_the_list() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-spend");
    let _keep = dir;
    q.set_spend_index(true);
    let script_a = vec![0x51];
    let sh_a = script_hash(&script_a);
    let (header, coin) = coinbase(0, Fk::NULL, None, script_a);
    let txid_coin = coin.tx.txid;
    let prev = q.connect_block(Height(0), &header, &[coin]).unwrap();
    let create_fk = q
        .store
        .get_fk_by_txid_tip(&txid_coin)
        .unwrap()
        .expect("coinbase fk");
    let (header, mut spend) = coinbase(1, prev, Some(header.hash), vec![0x53]);
    spend.tx.txid[31] = 0x5e;
    spend.inputs[0].prev_txid = txid_coin;
    spend.inputs[0].parent = rbitcoin_store::InputParent::Prevout { create_fk, vout: 0 };
    let txid_spend = spend.tx.txid;
    q.connect_block(Height(1), &header, &[spend]).unwrap();
    let spend_fk = q
        .store
        .get_fk_by_txid_tip(&txid_spend)
        .unwrap()
        .expect("spend fk");
    let rows = pad_history(&[create_fk, spend_fk]);
    let coin = 50_0000_0000i64;
    q.store
        .scripthash
        .install_history(
            &sh_a,
            &rows,
            rows.len() as u32,
            &ShHistoryStats {
                tx_count: rows.len() as u32,
                funded_txo_count: 1,
                funded_txo_sum: coin,
                spent_txo_count: 1,
                spent_txo_sum: coin,
            },
        )
        .unwrap();
    assert!(
        q.scripthash_listunspent(&sh_a).unwrap().is_empty(),
        "a spent output is not a utxo"
    );
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    let newest = HistoryFilter {
        limit: Some(1),
        order: HistoryOrder::NewestFirst,
        ..HistoryFilter::open()
    };
    let summed = q
        .scripthash_history_summary_filtered_in(&sh_a, &newest, &view)
        .unwrap()
        .rows;
    assert_eq!(summed.len(), 1);
    assert_eq!(summed[0].txid, txid_spend);
    assert_eq!(summed[0].value, -coin);
    let mut walk = rbitcoin_query::scripthash::ShHistoryWalk::new(&sh_a, &view, 1);
    let first = walk.next_rows(&q).unwrap().expect("coinbase row");
    assert_eq!(first[0].txid, txid_coin);
    let second = walk.next_rows(&q).unwrap().expect("spend row");
    assert_eq!(second[0].txid, txid_spend);
    assert!(walk.next_rows(&q).unwrap().is_none());
}

/// An empty confirmed list is the end of the walk while the pin is live, and
/// `Stale` when the pin's block has left the chain.
#[test]
fn history_walk_of_an_empty_list_reports_a_moved_view() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-empty-walk");
    let _keep = dir;
    let (header, coin) = coinbase(0, Fk::NULL, None, vec![0x51]);
    q.connect_block(Height(0), &header, &[coin]).unwrap();
    let sh = [0xab; 32];
    let rows = pad_history(&[]);
    q.store
        .scripthash
        .install_history(
            &sh,
            &rows,
            rows.len() as u32,
            &ShHistoryStats {
                tx_count: rows.len() as u32,
                funded_txo_count: 0,
                funded_txo_sum: 0,
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
        )
        .unwrap();
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    let mut live = rbitcoin_query::scripthash::ShHistoryWalk::new(&sh, &view, 1);
    assert!(live.next_rows(&q).unwrap().is_none());
    rbitcoin_query::chain_view::before_next_still_live(|query| {
        query.disconnect_tip().unwrap();
    });
    let mut walk = rbitcoin_query::scripthash::ShHistoryWalk::new(&sh, &view, 1);
    let err = walk.next_rows(&q).unwrap_err();
    assert!(matches!(err, rbitcoin_store::StoreError::Stale(_)), "{err}");
}
