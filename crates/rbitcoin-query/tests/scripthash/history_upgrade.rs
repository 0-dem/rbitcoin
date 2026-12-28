//! The history upgrade is off until the node asks for it. A second pass
//! leaves a finished key's last page where it is. A later block's connect
//! and disconnect move that key's list and header, and the genesis coinbase
//! stays out of both.

use rbitcoin_primitives::{Fk, Height};
use rbitcoin_query::testutil::FixtureChain;
use rbitcoin_query::TxApply;
use rbitcoin_store::scripthash_slabs::SH_MEGAKEY_MIN_FKS;
use rbitcoin_store::{script_hash, HeaderRecord, InputRecord, OutputRecord, ShHeadValue, TxRecord};

const COIN: u64 = 50_0000_0000;

struct Built {
    sh_a: [u8; 32],
    sh_b: [u8; 32],
    sh_d: [u8; 32],
    sh_f: [u8; 32],
    sh_skip: [u8; 32],
    genesis_txid: [u8; 32],
    payer_txids: Vec<[u8; 32]>,
    tip_fk: Fk,
    tip_hash: [u8; 32],
}

fn tx_at(i: u32, mark: u8, inputs: Vec<InputRecord>, outputs: Vec<OutputRecord>) -> TxApply {
    let mut txid = [0u8; 32];
    txid[0..4].copy_from_slice(&i.to_le_bytes());
    txid[31] = mark;
    TxApply {
        tx: TxRecord {
            txid,
            version: 1,
            locktime: 0,
            input_count: inputs.len() as u32,
            output_count: outputs.len() as u32,
        },
        inputs,
        outputs,
    }
}

fn header_at(h: u32, prev: Fk, parent_hash: Option<[u8; 32]>) -> HeaderRecord {
    let version = 1;
    let timestamp = h + 1;
    let bits = 0x207f_ffff;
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
    HeaderRecord {
        prev_fk: prev,
        version,
        timestamp,
        bits,
        nonce,
        merkle_root: merkle,
        hash,
        size: 0,
        weight: 0,
    }
}

fn coinbase_in(h: u32) -> InputRecord {
    InputRecord {
        prev_txid: [0u8; 32],
        parent: rbitcoin_store::InputParent::Coinbase,
        sequence: u32::MAX,
        script_sig: vec![h as u8],
        witness: vec![],
    }
}

/// Height 0 pays A once (the genesis coinbase). Height 1 pays A from
/// `SH_MEGAKEY_MIN_FKS` later transactions, pays an electrs-skipped script
/// from each of those, and pays a below-floor script from one fewer.
fn connect_floor(q: &rbitcoin_query::Query) -> Built {
    let script_a = vec![0x51];
    let script_b = vec![0x52];
    let script_f = vec![0x53];
    let script_d = vec![0x54];
    let script_skip = vec![0x6a];
    let payers = SH_MEGAKEY_MIN_FKS;
    let header0 = header_at(0, Fk::NULL, None);
    let genesis = tx_at(
        0,
        0xcb,
        vec![coinbase_in(0)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    let genesis_txid = genesis.tx.txid;
    q.set_genesis_coinbase_txid(genesis_txid);
    let prev0 = q
        .connect_block(Height(0), &header0, &[genesis])
        .expect("genesis connects");

    let mut fund_outs = Vec::with_capacity(payers as usize + 1);
    for _ in 0..payers {
        fund_outs.push(OutputRecord::unspent(COIN, script_f.clone()));
    }
    fund_outs.push(OutputRecord::unspent(COIN, script_b.clone()));
    let fund = tx_at(0, 0xcc, vec![coinbase_in(1)], fund_outs);
    let fund_txid = fund.tx.txid;
    let mut txs = Vec::with_capacity(payers as usize + 1);
    txs.push(fund);
    let mut payer_txids = Vec::with_capacity(payers as usize);
    for i in 1..=payers {
        let mut outs = vec![
            OutputRecord::unspent(COIN, script_a.clone()),
            OutputRecord::unspent(0, script_skip.clone()),
        ];
        if i < payers {
            outs.push(OutputRecord::unspent(0, script_d.clone()));
        }
        let payer = tx_at(
            i,
            0xcc,
            vec![InputRecord {
                prev_txid: fund_txid,
                parent: rbitcoin_store::InputParent::Prevout {
                    create_fk: Fk(1),
                    vout: i - 1,
                },
                sequence: u32::MAX,
                script_sig: vec![i as u8],
                witness: vec![],
            }],
            outs,
        );
        payer_txids.push(payer.tx.txid);
        txs.push(payer);
    }
    let header1 = header_at(1, prev0, Some(header0.hash));
    let tip_fk = q
        .connect_block(Height(1), &header1, &txs)
        .expect("floor block connects");
    Built {
        sh_a: script_hash(&script_a),
        sh_b: script_hash(&script_b),
        sh_d: script_hash(&script_d),
        sh_f: script_hash(&script_f),
        sh_skip: script_hash(&script_skip),
        genesis_txid,
        payer_txids,
        tip_fk,
        tip_hash: header1.hash,
    }
}

fn meta_ver(q: &rbitcoin_query::Query) -> u16 {
    let bytes = std::fs::read(q.store.path().join("meta")).expect("store meta");
    u16::from_le_bytes([bytes[4], bytes[5]])
}

fn last_page(q: &rbitcoin_query::Query, sh: &[u8; 32]) -> u64 {
    match q.store.scripthash.head_value(sh).unwrap() {
        Some(ShHeadValue::Extent { last_page }) => last_page,
        other => panic!("history key is an extent, got {other:?}"),
    }
}

fn fk_of(q: &rbitcoin_query::Query, txid: &[u8; 32]) -> Fk {
    q.store
        .get_fk_by_txid_tip(txid)
        .unwrap()
        .expect("txid is confirmed")
}

fn assert_create_only(q: &rbitcoin_query::Query, built: &Built) {
    assert_eq!(meta_ver(q), 31, "create-only open stays schema 31");
    assert!(
        q.store
            .scripthash
            .history_stats(&built.sh_a)
            .unwrap()
            .is_none(),
        "a megakey stays ver=2 until promotion"
    );
    assert!(
        matches!(
            q.store.scripthash.head_value(&built.sh_a).unwrap(),
            Some(ShHeadValue::Extent { .. })
        ),
        "the paying key is already past the extent floor"
    );
    assert_eq!(
        q.store.scripthash.create_count(&built.sh_a).unwrap(),
        SH_MEGAKEY_MIN_FKS + 1,
        "the create index still holds the genesis coinbase"
    );
    for sh in [&built.sh_b, &built.sh_d, &built.sh_f, &built.sh_skip] {
        assert!(q.store.scripthash.history_stats(sh).unwrap().is_none());
    }
    assert_eq!(
        q.store.scripthash.create_count(&built.sh_skip).unwrap(),
        SH_MEGAKEY_MIN_FKS,
        "the skipped script is large enough to promote"
    );
    assert_eq!(
        q.store.scripthash.create_count(&built.sh_d).unwrap(),
        SH_MEGAKEY_MIN_FKS - 1
    );
}

fn assert_promoted(q: &rbitcoin_query::Query, built: &Built, extra: &[Fk]) {
    let genesis = fk_of(q, &built.genesis_txid);
    let mut want: Vec<Fk> = built.payer_txids.iter().map(|id| fk_of(q, id)).collect();
    want.extend_from_slice(extra);
    let got = q.store.scripthash.create_fks(&built.sh_a).unwrap();
    assert_eq!(got, want, "the list is the paying rows, oldest first");
    assert!(
        !got.contains(&genesis),
        "genesis coinbase is not a history row"
    );
    let stats = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("ver=3 header");
    let n = want.len() as u32;
    let funded = n;
    let spent = extra.len() as u32;
    assert_eq!(stats.tx_count, n);
    assert_eq!(stats.funded_txo_count, funded);
    assert_eq!(
        stats.funded_txo_sum,
        i64::try_from(COIN).unwrap() * i64::from(funded)
    );
    assert_eq!(stats.spent_txo_count, spent);
    assert_eq!(
        stats.spent_txo_sum,
        i64::try_from(COIN).unwrap() * i64::from(spent)
    );
    let chain = q.scripthash_chain_stats(&built.sh_a).unwrap();
    assert_eq!(chain.tx_count, stats.tx_count);
    assert_eq!(chain.funded_txo_sum, stats.funded_txo_sum);
    assert_eq!(chain.spent_txo_sum, stats.spent_txo_sum);
    assert_eq!(meta_ver(q), 31, "a 52-byte history header does not publish schema 32");
    for sh in [&built.sh_b, &built.sh_d, &built.sh_f, &built.sh_skip] {
        assert!(
            q.store.scripthash.history_stats(sh).unwrap().is_none(),
            "below-floor and electrs-skipped keys stay create-only"
        );
    }
}

/// Flag off leaves schema 31 and a ver=2 megakey. The flagged pass promotes
/// once, resumes, then a later block moves the list and the header both ways.
#[test]
fn history_upgrade_resumes_and_follows_connect() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-upgrade");
    let _keep = dir;
    let built = connect_floor(&q);
    assert_create_only(&q, &built);

    q.index_sh_spends().expect("flagged promotion");
    assert_promoted(&q, &built, &[]);
    let page = last_page(&q, &built.sh_a);
    q.index_sh_spends().expect("second promotion resumes");
    assert_eq!(
        last_page(&q, &built.sh_a),
        page,
        "a finished key is not rewritten"
    );
    assert_promoted(&q, &built, &[]);

    let spend = tx_at(
        1,
        0xcd,
        vec![InputRecord {
            prev_txid: *built.payer_txids.last().expect("a payer"),
            parent: rbitcoin_store::InputParent::Prevout {
                create_fk: Fk(1),
                vout: 0,
            },
            sequence: u32::MAX,
            script_sig: vec![0xcd],
            witness: vec![],
        }],
        vec![OutputRecord::unspent(COIN, vec![0x51])],
    );
    let spend_txid = spend.tx.txid;
    let header2 = header_at(2, built.tip_fk, Some(built.tip_hash));
    let coin2 = tx_at(
        0,
        0xcd,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, vec![0x55])],
    );
    q.connect_block(Height(2), &header2, &[coin2, spend])
        .expect("later block connects onto the history key");
    let spend_fk = fk_of(&q, &spend_txid);
    assert_promoted(&q, &built, &[spend_fk]);

    q.disconnect_tip().expect("later block disconnects");
    assert_promoted(&q, &built, &[]);
    assert!(last_page(&q, &built.sh_a) > 0);
}
