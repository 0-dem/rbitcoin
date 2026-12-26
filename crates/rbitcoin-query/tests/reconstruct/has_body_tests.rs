use rbitcoin_primitives::{Fk, Height};
use rbitcoin_query::testutil::{tiny_query_labeled, FixtureChain};
use rbitcoin_query::TxApply;
use rbitcoin_store::{HeaderRecord, InputRecord, OutputRecord, TxRecord};

fn coinbase_at(
    h: u32,
    prev: Fk,
    parent_hash: Option<[u8; 32]>,
    tag: u8,
) -> (HeaderRecord, TxApply) {
    let version = 1;
    let timestamp = h + 1;
    let bits = 0x207fffff;
    let nonce = h;
    let mut merkle = [0u8; 32];
    merkle[0..4].copy_from_slice(&h.to_le_bytes());
    merkle[4] = tag;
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
    txid[30] = tag;
    txid[31] = 0xcb;
    let ta = TxApply {
        tx: TxRecord {
            txid,
            version: 1,
            locktime: 0,
            input_count: 1,
            output_count: 1,
        },
        inputs: vec![InputRecord::coinbase(u32::MAX, vec![h as u8, tag], vec![])],
        outputs: vec![OutputRecord::unspent(50_0000_0000, vec![0x51])],
    };
    (header, ta)
}

#[test]
fn has_reconstructable_archived_body_respects_prune_seqsigwit() {
    let (_dir, q) = tiny_query_labeled("has-reconstructable-prune");
    assert!(!q.has_reconstructable_archived_body(&[0xff; 32]).unwrap());

    let (h0, cb0) = coinbase_at(0, Fk::NULL, None, 0x71);
    let h0_fk = q.connect_block(Height(0), &h0, &[cb0]).unwrap();
    let (h1, cb1) = coinbase_at(1, h0_fk, Some(h0.hash), 0x72);
    let h1_fk = q.connect_block(Height(1), &h1, &[cb1]).unwrap();
    assert!(q.has_reconstructable_archived_body(&h0.hash).unwrap());
    assert!(q.has_reconstructable_archived_body(&h1.hash).unwrap());

    q.set_prune_seqsigwit(true).unwrap();
    q.apply_prune_seqsigwit_tip().unwrap();
    let (h2, cb2) = coinbase_at(2, h1_fk, Some(h1.hash), 0x74);
    q.connect_block(Height(2), &h2, &[cb2]).unwrap();
    let h2_first = q.block_tx_fks(Height(2)).unwrap()[0];
    assert!(q.seqsigwit_ram_inputs(h2_first).is_some());
    assert!(q.has_reconstructable_archived_body(&h2.hash).unwrap());

    let (unconn, unconn_cb) = coinbase_at(1, h0_fk, Some(h0.hash), 0x73);
    q.commit_class_a_only(&unconn, &[unconn_cb]).unwrap();
    q.set_pruneheight(Some(Height(0))).unwrap();
    q.clear_seqsigwit_ram_window();
    assert!(!q.has_reconstructable_archived_body(&h0.hash).unwrap());
    assert!(q.has_reconstructable_archived_body(&h1.hash).unwrap());
    assert!(q.has_reconstructable_archived_body(&h2.hash).unwrap());
    assert!(!q.has_reconstructable_archived_body(&unconn.hash).unwrap());
}
