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
        .install_history(sh_a, &rows, rows.len() as u32, &stats, None)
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
    let tip = q
        .scripthash_chain_stats(&chain.sh_a)
        .expect("tip stats of a history key skip the create cap");
    assert_eq!(tip.funded_txo_count, 2);
    assert_eq!(tip.funded_txo_sum, 100_0000_0000);
    assert_eq!(
        q.scripthash_balance(&chain.sh_a)
            .expect("balance of a history key skips the create cap")
            .confirmed,
        tip.funded_txo_sum - tip.spent_txo_sum
    );
    assert_pages(
        &q,
        &chain.sh_a,
        chain.txid_old,
        chain.txid_new,
        chain.txid_mid,
    );
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    let err = q
        .scripthash_history_filtered_in(
            &chain.sh_b,
            &HistoryFilter {
                limit: Some(1),
                order: HistoryOrder::NewestFirst,
                ..HistoryFilter::open()
            },
            &view,
        )
        .unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::ShCreatesCap { .. }),
        "a limited page of a create-only key over the cap still stops: {err}"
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
            None,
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

/// One block of confirmed rows, enough to fill more than one history page.
fn connect_long(q: &rbitcoin_query::Query, n: u32) -> ([u8; 32], Vec<[u8; 32]>) {
    let script = vec![0x51];
    let sh = script_hash(&script);
    let mut txs = Vec::with_capacity(n as usize);
    for i in 0..n {
        let mut txid = [0u8; 32];
        txid[0..4].copy_from_slice(&i.to_le_bytes());
        txid[31] = 0xcb;
        let parent = if i == 0 {
            rbitcoin_store::InputParent::Coinbase
        } else {
            rbitcoin_store::InputParent::Prevout {
                create_fk: Fk(1),
                vout: 0,
            }
        };
        let prev_txid = if i == 0 {
            [0u8; 32]
        } else {
            let mut id = [0u8; 32];
            id[31] = 0xcb;
            id
        };
        txs.push(TxApply {
            tx: rbitcoin_store::TxRecord {
                txid,
                version: 1,
                locktime: 0,
                input_count: 1,
                output_count: 1,
            },
            inputs: vec![rbitcoin_store::InputRecord {
                prev_txid,
                parent,
                sequence: u32::MAX,
                script_sig: vec![i as u8],
                witness: vec![],
            }],
            outputs: vec![rbitcoin_store::OutputRecord::unspent(
                50_0000_0000,
                script.clone(),
            )],
        });
    }
    let (header, _) = coinbase(0, Fk::NULL, None, script);
    q.connect_block(Height(0), &header, &txs).unwrap();
    (sh, txs.into_iter().map(|t| t.tx.txid).collect())
}

fn install_long(q: &rbitcoin_query::Query, sh: &[u8; 32], txids: &[[u8; 32]]) -> Vec<Fk> {
    let mut rows = Vec::with_capacity(txids.len());
    for txid in txids {
        rows.push(
            q.store
                .get_fk_by_txid_tip(txid)
                .unwrap()
                .expect("connected fk"),
        );
    }
    for w in rows.windows(2) {
        assert!(w[0].0 < w[1].0, "block order is fk order");
    }
    let coin = 50_0000_0000i64;
    let n = rows.len() as u32;
    q.store
        .scripthash
        .install_history(
            sh,
            &rows,
            n,
            &ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: coin.saturating_mul(i64::from(n)),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .unwrap();
    rows
}

fn summary_page(
    q: &rbitcoin_query::Query,
    sh: &[u8; 32],
    view: &rbitcoin_query::ChainView,
    filter: &HistoryFilter,
) -> rbitcoin_query::scripthash::FilteredHistory<rbitcoin_query::ScriptHashTxSummary> {
    rbitcoin_store::scripthash::reset_sh_body_page_reads();
    q.scripthash_history_summary_filtered_in(sh, filter, view)
        .unwrap()
}

/// A limited page matches the same slice of a full ordered scan, and the
/// body pages it reads stay a handful no matter how long the list is.
#[test]
fn history_list_pages_seek_instead_of_reading_the_extent() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-seek");
    let _keep = dir;
    let n = 6_000u32;
    let (sh, txids) = connect_long(&q, n);
    let _rows = install_long(&q, &sh, &txids);
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    let full = q
        .scripthash_history_filtered_in(
            &sh,
            &HistoryFilter {
                order: HistoryOrder::HeightAsc,
                ..HistoryFilter::open()
            },
            &view,
        )
        .unwrap();
    assert_eq!(
        full.rows.len(),
        n as usize,
        "the scan is every confirmed row"
    );
    rbitcoin_store::scripthash::reset_sh_body_page_reads();
    let _ = q.store.scripthash.create_fks(&sh).unwrap();
    let full_pages = rbitcoin_store::scripthash::sh_body_page_reads();
    assert!(
        full_pages > 2,
        "the list occupies more than one body page ({full_pages})"
    );
    let limit = 25usize;
    let check = |order: HistoryOrder, start: usize| {
        let filter = HistoryFilter {
            limit: Some(limit),
            order,
            ..HistoryFilter::open()
        };
        let page = summary_page(&q, &sh, &view, &filter);
        assert!(!page.cursor_missing);
        assert_eq!(page.rows.len(), limit);
        let end = full.rows.len() - start;
        let expect: Vec<[u8; 32]> = match order {
            HistoryOrder::HeightAsc => full.rows[start..start + limit]
                .iter()
                .map(|r| r.txid)
                .collect(),
            HistoryOrder::NewestFirst => full.rows[end - limit..end]
                .iter()
                .rev()
                .map(|r| r.txid)
                .collect(),
        };
        for (got, want) in page.rows.iter().zip(expect.iter()) {
            assert_eq!(got.txid, *want);
            assert_eq!(got.value, row_value(want));
        }
        let reads = rbitcoin_store::scripthash::sh_body_page_reads();
        assert!(
            reads <= 2,
            "a page of {limit} read {reads} body pages; the full list read {full_pages}"
        );
        page
    };
    let newest = check(HistoryOrder::NewestFirst, 0);
    let older = HistoryFilter {
        after_txid: Some(newest.rows.last().unwrap().txid),
        limit: Some(limit),
        order: HistoryOrder::NewestFirst,
        ..HistoryFilter::open()
    };
    let older_page = summary_page(&q, &sh, &view, &older);
    assert!(!older_page.cursor_missing);
    assert_eq!(older_page.rows.len(), limit);
    let end = full.rows.len() - limit;
    for (got, want) in older_page
        .rows
        .iter()
        .zip(full.rows[end - limit..end].iter().rev())
    {
        assert_eq!(got.txid, want.txid);
        assert_eq!(got.value, row_value(&want.txid));
    }
    assert!(rbitcoin_store::scripthash::sh_body_page_reads() <= 2);
    let oldest = check(HistoryOrder::HeightAsc, 0);
    let next = HistoryFilter {
        after_txid: Some(oldest.rows.last().unwrap().txid),
        limit: Some(limit),
        order: HistoryOrder::HeightAsc,
        ..HistoryFilter::open()
    };
    let next_page = summary_page(&q, &sh, &view, &next);
    assert!(!next_page.cursor_missing);
    assert_eq!(next_page.rows.len(), limit);
    for (got, want) in next_page
        .rows
        .iter()
        .zip(full.rows[limit..limit * 2].iter())
    {
        assert_eq!(got.txid, want.txid);
        assert_eq!(got.value, row_value(&want.txid));
    }
    assert!(rbitcoin_store::scripthash::sh_body_page_reads() <= 2);
    for order in [HistoryOrder::NewestFirst, HistoryOrder::HeightAsc] {
        let empty = summary_page(
            &q,
            &sh,
            &view,
            &HistoryFilter {
                limit: Some(0),
                order,
                ..HistoryFilter::open()
            },
        );
        assert!(empty.rows.is_empty(), "limit 0 is an empty page");
        assert!(!empty.cursor_missing);
        assert_eq!(
            rbitcoin_store::scripthash::sh_body_page_reads(),
            0,
            "limit 0 does not walk the extent"
        );
    }
}

/// Blocks above the watermark are a pending suffix of a history list. A
/// limited page seeks that suffix instead of reading every body page.
#[test]
fn history_page_seeks_across_a_pending_suffix() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-pending-seek");
    let _keep = dir;
    let script_a = vec![0x51];
    let script_b = vec![0x52];
    let script_c = vec![0x53];
    let sh = script_hash(&script_a);
    let mut prev = Fk::NULL;
    let mut parent = None;
    for h in 0..=260u32 {
        let script = if h == 5 {
            script_b.clone()
        } else if h == 260 {
            script_c.clone()
        } else {
            script_a.clone()
        };
        let (header, ta) = coinbase(h, prev, parent, script);
        parent = Some(header.hash);
        prev = q.connect_block(Height(h), &header, &[ta]).unwrap();
    }
    let txid = |h: u32| {
        let mut id = [0u8; 32];
        id[0..4].copy_from_slice(&h.to_le_bytes());
        id[31] = 0xcb;
        id
    };
    let fk = |h: u32| {
        q.store
            .get_fk_by_txid_tip(&txid(h))
            .unwrap()
            .expect("connected fk")
    };
    let mut rows = Vec::new();
    for h in 0..=257u32 {
        if h == 5 {
            continue;
        }
        rows.push(fk(h));
    }
    assert_eq!(rows.len(), SH_MEGAKEY_MIN_FKS as usize);
    let n = rows.len() as u32;
    let coin = 50_0000_0000i64;
    q.store
        .scripthash
        .install_history(
            &sh,
            &rows,
            n,
            &ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: coin.saturating_mul(i64::from(n)),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .unwrap();
    q.set_sh_indexed_through_height(Some(257));
    let view = q.pin_chain_view().unwrap().expect("tip");
    assert_eq!(view.height.0, 260);
    let full = q
        .scripthash_history_filtered_in(
            &sh,
            &HistoryFilter {
                order: HistoryOrder::HeightAsc,
                ..HistoryFilter::open()
            },
            &view,
        )
        .unwrap();
    let ids: Vec<[u8; 32]> = full.rows.iter().map(|row| row.txid).collect();
    assert_eq!(ids.first().copied(), Some(txid(0)));
    assert_eq!(
        ids.last().copied(),
        Some(txid(259)),
        "pending rows join the list"
    );
    assert!(!ids.contains(&txid(5)), "the foreign mid fk is not a row");
    assert!(!ids.contains(&txid(260)), "a later foreign fk is not a row");
    let page = |order: HistoryOrder, limit: usize, after: Option<[u8; 32]>, keep_older: bool| {
        q.scripthash_history_summary_filtered_in(
            &sh,
            &HistoryFilter {
                limit: Some(limit),
                order,
                after_txid: after,
                after_absent_keeps_older: keep_older,
                ..HistoryFilter::open()
            },
            &view,
        )
        .unwrap()
    };
    let txids_of = |rows: &[rbitcoin_query::ScriptHashTxSummary]| -> Vec<[u8; 32]> {
        rows.iter().map(|row| row.txid).collect()
    };
    let newest = page(HistoryOrder::NewestFirst, 1, None, false);
    assert_eq!(txids_of(&newest.rows), vec![txid(259)]);
    assert!(!newest.cursor_missing);
    let oldest = page(HistoryOrder::HeightAsc, 1, None, false);
    assert_eq!(txids_of(&oldest.rows), vec![txid(0)]);
    let all_asc = page(HistoryOrder::HeightAsc, ids.len(), None, false);
    assert_eq!(txids_of(&all_asc.rows), ids);
    let mut reversed = ids.clone();
    reversed.reverse();
    let all_new = page(HistoryOrder::NewestFirst, ids.len(), None, false);
    assert_eq!(txids_of(&all_new.rows), reversed);
    let after_pending = page(HistoryOrder::HeightAsc, 10, Some(txid(258)), false);
    assert_eq!(txids_of(&after_pending.rows), vec![txid(259)]);
    assert!(!after_pending.cursor_missing);
    let before_pending = page(HistoryOrder::NewestFirst, ids.len(), Some(txid(259)), false);
    let mut without_tip = reversed.clone();
    without_tip.remove(0);
    assert_eq!(txids_of(&before_pending.rows), without_tip);
    let absent_high = page(HistoryOrder::NewestFirst, 10, Some(txid(260)), false);
    assert!(absent_high.rows.is_empty());
    assert!(absent_high.cursor_missing);
    let keep_high = page(HistoryOrder::HeightAsc, ids.len(), Some(txid(260)), true);
    assert_eq!(txids_of(&keep_high.rows), ids);
    assert!(keep_high.cursor_missing);
    let keep_high_new = page(HistoryOrder::NewestFirst, ids.len(), Some(txid(260)), true);
    assert_eq!(txids_of(&keep_high_new.rows), reversed);
    assert!(keep_high_new.cursor_missing);
    let hole = page(HistoryOrder::HeightAsc, 10, Some(txid(5)), false);
    assert!(hole.rows.is_empty());
    assert!(hole.cursor_missing);
    let hole_keep = page(HistoryOrder::HeightAsc, ids.len(), Some(txid(5)), true);
    assert_eq!(txids_of(&hole_keep.rows), ids[..5]);
    assert!(hole_keep.cursor_missing);
    let hole_new = page(HistoryOrder::NewestFirst, 3, Some(txid(5)), true);
    assert_eq!(txids_of(&hole_new.rows), vec![txid(4), txid(3), txid(2)]);
    let tail = page(HistoryOrder::HeightAsc, 10, Some(txid(257)), false);
    assert_eq!(txids_of(&tail.rows), vec![txid(258), txid(259)]);
    assert!(!tail.cursor_missing);
    let early = page(HistoryOrder::HeightAsc, 1, Some(txid(0)), false);
    assert_eq!(txids_of(&early.rows), vec![txid(1)]);
    let back = page(HistoryOrder::NewestFirst, 3, Some(txid(20)), false);
    assert_eq!(txids_of(&back.rows), vec![txid(19), txid(18), txid(17)]);
}

/// The coinbase pays the script. Every later row spends that coin and pays it
/// again, so the net is zero.
fn row_value(txid: &[u8; 32]) -> i64 {
    let i = u32::from_le_bytes([txid[0], txid[1], txid[2], txid[3]]);
    if i == 0 {
        50_0000_0000
    } else {
        0
    }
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
            None,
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
