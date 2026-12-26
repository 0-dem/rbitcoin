//! Regression tests backported to `v0.10.x` from `master` (#2862, #2909, #2949).

use rbitcoin_primitives::{Fk, Height};
use rbitcoin_query::testutil::FixtureChain;
use rbitcoin_query::TxApply;
use rbitcoin_store::{HeaderRecord, InputRecord, OutputRecord, TxRecord};

fn coinbase(h: u32, prev: Fk, parent_hash: Option<[u8; 32]>) -> (HeaderRecord, TxApply) {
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
        outputs: vec![OutputRecord::unspent(50_0000_0000, vec![0x51])],
    };
    (header, ta)
}

fn sh() -> [u8; 32] {
    rbitcoin_store::script_hash(&[0x51])
}

/// A connection keeps the join of its last script until the tip moves. A
/// join read between the publish of a block and the write of its spend
/// slots lacks the block's spends, so the next read at the same tip joins
/// again. After the write the join is kept.
#[test]
fn a_join_read_before_the_spend_slots_is_not_kept() {
    let (_dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-join-slot-pending");
    q.set_spend_index(true);
    let (h0, mut coin) = coinbase(0, Fk::NULL, None);
    coin.outputs = [50, 60]
        .map(|v| OutputRecord::unspent(v, vec![0x51]))
        .to_vec();
    coin.tx.output_count = 2;
    let prev = q
        .connect_block(Height(0), &h0, std::slice::from_ref(&coin))
        .unwrap();
    let create_fk = q.block_tx_fks(Height(0)).unwrap()[0];

    // Block 1 spends the 50 and is published without its spend slots.
    let (h1, mut cb) = coinbase(1, prev, Some(h0.hash));
    cb.outputs = vec![OutputRecord::unspent(1, vec![0x52])];
    let mut spend = cb.clone();
    spend.tx.txid[31] = 0x5e;
    spend.inputs[0].prev_txid = coin.tx.txid;
    spend.inputs[0].parent = rbitcoin_store::InputParent::Prevout { create_fk, vout: 0 };
    q.commit_class_a_only(&h1, &[cb, spend]).unwrap();
    let (header_fk, _) = q.get_header_by_hash(&h1.hash).unwrap().unwrap();
    let block = rbitcoin_query::ConfirmPrepared {
        height: Height(1),
        header_fk,
        tx_fks: q.header_tx_fks(header_fk, None).unwrap().unwrap(),
        hash: h1.hash,
    };
    let token = q.store().note_spend_annotate_pending(1);
    q.confirm_blocks_run(std::slice::from_ref(&block)).unwrap();
    q.apply_sh_pending().unwrap();
    let mut slot = None;
    q.scripthash_balance_slot(&sh(), &mut slot).unwrap();

    q.annotate_spends_for_confirmed(&[block]).unwrap();
    q.store().clear_spend_annotate_pending(token);
    let kept = q.scripthash_balance_slot(&sh(), &mut slot).unwrap();
    assert_eq!(kept.confirmed, 60, "the block's spend counts");
    let joined = slot.clone().expect("kept");
    q.scripthash_balance_slot(&sh(), &mut slot).unwrap();
    assert!(
        std::sync::Arc::ptr_eq(&joined, slot.as_ref().unwrap()),
        "one join per tip"
    );
}

/// A join read while its block is off the chain lacks the block's outputs.
/// The block can come back, with the same hash, so that join is not kept.
#[test]
fn a_join_read_while_its_block_is_disconnected_is_not_kept() {
    let (_dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-join-moved-view");
    let (h0, cb0) = coinbase(0, Fk::NULL, None);
    let prev = q.connect_block(Height(0), &h0, &[cb0]).unwrap();
    let (h1, cb1) = coinbase(1, prev, Some(h0.hash));
    let block = [cb1];
    q.connect_block(Height(1), &h1, &block).unwrap();
    let view = q.pin_chain_view().unwrap().expect("tip");
    let want = q.scripthash_balance(&sh()).unwrap().confirmed;

    q.disconnect_tip().unwrap();
    let mut slot = None;
    q.ensure_sh_join_slot_in(&sh(), &mut slot, &view).unwrap();
    q.connect_block(Height(1), &h1, &block).unwrap();
    let got = q.scripthash_balance_slot(&sh(), &mut slot).unwrap();
    assert_eq!(got.confirmed, want, "the block is back");

    // The block leaves in the middle of a read, comes back in the middle of
    // one, or does both.
    let view = q.pin_chain_view().unwrap().expect("tip");
    let key = |during: &dyn Fn()| {
        let read = || {
            during();
            Ok(())
        };
        q.read_for_join_slot(&view, read).unwrap().0
    };
    let leave = || q.disconnect_tip().unwrap();
    let come_back = || {
        q.connect_block(Height(1), &h1, &block).unwrap();
    };
    assert_eq!(key(&|| ()), view.hash, "nothing moved");
    let both = || {
        leave();
        come_back();
    };
    assert_eq!(key(&both), [0; 32]);
    leave();
    assert_eq!(key(&come_back), [0; 32]);
    // The block comes back right before the read, and its spend slots are
    // not written yet.
    leave();
    let (header, txs) = (h1.clone(), block.to_vec());
    rbitcoin_query::chain_view::before_next_still_live(move |q| {
        q.connect_block(Height(1), &header, &txs).unwrap();
        q.store().note_spend_annotate_pending(1);
    });
    assert_eq!(key(&|| ()), [0; 32]);
    let token = q.store().spend_annotate_token();
    q.store().clear_spend_annotate_pending(token);
    assert_eq!(key(&|| ()), view.hash, "the spend slots are written");
    // A disconnect moves the tip first and the generation after it.
    let tip_only = || {
        let write = rbitcoin_store::ClassCWrite::new();
        q.store()
            .confirmed
            .disconnect_tip(&write, Height(1))
            .unwrap();
    };
    assert_eq!(key(&tip_only), [0; 32]);
}

/// Decoded `n_out` accumulates across unpaged joins, short newest-first pages,
/// height-ascending pages, and `ShHistoryWalk` to escalate to
/// `--heavy-sh-creates`, while `--max-sh-creates` continues counting outputs
/// paying the script (checked before escalating when a wave can hit the cap).
#[test]
fn sh_reads_account_decoded_n_out_and_escalate_heavy_turn() {
    use rbitcoin_query::scripthash::{HistoryFilter, HistoryOrder, ShJoinNeed};

    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-decoded-n-out");
    let target: &[u8] = &[0x60];
    let other: &[u8] = &[0x53];
    let make_mixed = |h: u32, prev: Fk, parent_hash: Option<[u8; 32]>| {
        let (hdr, mut tx) = coinbase(h, prev, parent_hash);
        tx.tx.output_count = 4;
        tx.outputs = vec![
            OutputRecord::unspent(10, target.to_vec()),
            OutputRecord::unspent(1, other.to_vec()),
            OutputRecord::unspent(1, other.to_vec()),
            OutputRecord::unspent(1, other.to_vec()),
        ];
        (hdr, tx)
    };
    let (h0, mut t0) = make_mixed(0, Fk::NULL, None);
    t0.outputs[1] = OutputRecord::unspent(1, target.to_vec());
    t0.outputs[2] = OutputRecord::unspent(1, target.to_vec());
    let h0fk = q.connect_block(Height(0), &h0, &[t0]).unwrap();
    let (h1, mut t1) = make_mixed(1, h0fk, Some(h0.hash));
    t1.outputs[1] = OutputRecord::unspent(1, target.to_vec());
    let h1fk = q.connect_block(Height(1), &h1, &[t1]).unwrap();
    let (h2, t2) = make_mixed(2, h1fk, Some(h1.hash));
    q.connect_block(Height(2), &h2, &[t2]).unwrap();

    let target_sh = rbitcoin_store::script_hash(target);
    let view = q.pin_sh_chain_view().unwrap().expect("view");
    let mut fks = q.block_tx_fks(Height(0)).unwrap();
    fks.extend(q.block_tx_fks(Height(1)).unwrap());
    fks.extend(q.block_tx_fks(Height(2)).unwrap());

    // 1. Unpaged join: 3 creates (6 matching, 12 total decoded n_out). With
    //    cap=0, heavy=7, escalation comes strictly from decoded n_out before decode.
    q.set_max_sh_creates(0);
    q.set_heavy_sh_creates(7);
    let held = std::sync::Arc::clone(&q.heavy_sh_join)
        .try_acquire_owned()
        .expect("turn free");
    let _ = q.sample_reset_sh_decode_wave_peak();
    let err = q
        .sh_join_limited(&target_sh, ShJoinNeed::HISTORY, None, &view, None)
        .map(|_| ())
        .unwrap_err();
    assert_eq!(err.to_string(), "heavy turn busy");
    assert_eq!(q.sample_reset_sh_decode_wave_peak(), 0);
    drop(held);
    let outs = q
        .sh_join_limited(&target_sh, ShJoinNeed::HISTORY, None, &view, None)
        .unwrap();
    assert_eq!(outs.len(), 6);
    assert_eq!(q.heavy_sh_join.available_permits(), 1);

    // 2. Doomed unpaged join (cap=4, heavy=4) returns ShOutputsCap before taking turn.
    q.set_max_sh_creates(4);
    q.set_heavy_sh_creates(4);
    let held = std::sync::Arc::clone(&q.heavy_sh_join)
        .try_acquire_owned()
        .expect("turn free");
    let err = q
        .sh_join_limited(&target_sh, ShJoinNeed::HISTORY, None, &view, None)
        .map(|_| ())
        .unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::ShOutputsCap { .. }),
        "expected ShOutputsCap before heavy turn, got {err:?}"
    );
    drop(held);

    // 3. ShortPage (NewestFirst): 3 mixed creates carry 12 decoded n_out > heavy=6.
    q.set_max_sh_creates(0);
    q.set_heavy_sh_creates(6);
    let held = std::sync::Arc::clone(&q.heavy_sh_join)
        .try_acquire_owned()
        .expect("turn free");
    let filter = HistoryFilter::esplora_chain_page(None);
    let busy = q
        .scripthash_history_summary_filtered_in(&target_sh, &filter, &view)
        .unwrap_err();
    assert_eq!(busy.to_string(), "heavy turn busy");
    drop(held);
    let ok = q
        .scripthash_history_summary_filtered_in(&target_sh, &filter, &view)
        .expect("served once heavy turn is free");
    assert_eq!(ok.rows.len(), 3);
    assert_eq!(q.heavy_sh_join.available_permits(), 1);

    // 4. HeightAsc paged scan (join_page_waves): 12 decoded n_out > heavy=6.
    let mut asc = HistoryFilter::open();
    asc.limit = Some(3);
    asc.order = HistoryOrder::HeightAsc;
    let held = std::sync::Arc::clone(&q.heavy_sh_join)
        .try_acquire_owned()
        .expect("turn free");
    let asc_busy = q
        .join_page_waves(&target_sh, &fks, ShJoinNeed::HISTORY, &view, &asc)
        .map(|_| ())
        .unwrap_err();
    assert_eq!(asc_busy.to_string(), "heavy turn busy");
    drop(held);
    let (asc_rows, _, _) = q
        .join_page_waves(&target_sh, &fks, ShJoinNeed::HISTORY, &view, &asc)
        .expect("served once heavy turn is free");
    assert_eq!(asc_rows.len(), 6);
    assert_eq!(q.heavy_sh_join.available_permits(), 1);

    // 5. ShHistoryWalk: step 1 (4 <= 7) succeeds, step 2 (4 + 4 = 8 > 7)
    //    returns "heavy turn busy" without advancing cursor.
    q.set_max_sh_creates(0);
    q.set_heavy_sh_creates(7);
    let mut walk = rbitcoin_query::scripthash::ShHistoryWalk::new(&target_sh, &view, 1);
    let mut seen = Vec::new();
    seen.extend(walk.next_rows(&q).unwrap().expect("step 1"));
    let held = std::sync::Arc::clone(&q.heavy_sh_join)
        .try_acquire_owned()
        .expect("turn free");
    assert_eq!(
        walk.next_rows(&q).unwrap_err().to_string(),
        "heavy turn busy"
    );
    drop(held);
    while let Some(batch) = walk.next_rows(&q).unwrap() {
        seen.extend(batch);
    }
    assert_eq!(seen.len(), 3);
    assert_eq!(q.heavy_sh_join.available_permits(), 1);

    // 6. Post-decode escalation when cap == heavy == 4 (3 matching <= 4, 12 decoded > 4).
    let (dir_pd, q_pd) = rbitcoin_query::testutil::tiny_query_labeled("sh-post-decode-heavy");
    let (pd0, pd_t0) = make_mixed(0, Fk::NULL, None);
    let pd0fk = q_pd.connect_block(Height(0), &pd0, &[pd_t0]).unwrap();
    let (pd1, pd_t1) = make_mixed(1, pd0fk, Some(pd0.hash));
    let pd1fk = q_pd.connect_block(Height(1), &pd1, &[pd_t1]).unwrap();
    let (pd2, pd_t2) = make_mixed(2, pd1fk, Some(pd1.hash));
    q_pd.connect_block(Height(2), &pd2, &[pd_t2]).unwrap();
    let pd_view = q_pd.pin_sh_chain_view().unwrap().expect("pd_view");
    q_pd.set_max_sh_creates(4);
    q_pd.set_heavy_sh_creates(4);
    let held_pd = std::sync::Arc::clone(&q_pd.heavy_sh_join)
        .try_acquire_owned()
        .expect("turn free");
    let pd_busy = q_pd
        .sh_join_limited(&target_sh, ShJoinNeed::HISTORY, None, &pd_view, None)
        .map(|_| ())
        .unwrap_err();
    assert_eq!(pd_busy.to_string(), "heavy turn busy");
    drop(held_pd);
    let pd_outs = q_pd
        .sh_join_limited(&target_sh, ShJoinNeed::HISTORY, None, &pd_view, None)
        .unwrap();
    assert_eq!(pd_outs.len(), 3);
    assert_eq!(q_pd.heavy_sh_join.available_permits(), 1);
    drop(q_pd);
    let _ = std::fs::remove_dir_all(&dir_pd);
    drop(q);
    let _ = std::fs::remove_dir_all(&dir);
}
