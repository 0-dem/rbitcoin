//! Regression tests backported to `v0.10.x` from `master` (#2862, #2909, #2949).

use rbitcoin_primitives::{Fk, Height};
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
