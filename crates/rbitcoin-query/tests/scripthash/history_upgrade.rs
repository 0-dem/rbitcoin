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
    assert_eq!(meta_ver(q), 32, "the first ver=3 page advances the schema");
    rbitcoin_store::store::write_meta(q.store.path()).expect("rewrite meta");
    assert_eq!(meta_ver(q), 32, "a schema rewrite keeps the history meta");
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

/// A block that connected and then disconnected is not part of the history.
#[test]
fn history_upgrade_omits_an_undone_payer() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-undo");
    let _keep = dir;
    let built = connect_floor(&q);
    let extra = tx_at(
        2,
        0xce,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, vec![0x51])],
    );
    let header2 = header_at(2, built.tip_fk, Some(built.tip_hash));
    q.connect_block(Height(2), &header2, &[extra])
        .expect("extra payer connects");
    q.disconnect_tip().expect("extra payer disconnects");
    q.index_sh_spends().expect("promotion after the undo");
    assert_promoted(&q, &built, &[]);
}

/// Meta moves to 32 when a ver=3 key already exists and this pass installs
/// nobody, because every candidate stayed under the history row floor.
#[test]
fn history_upgrade_publishes_when_no_candidate_is_installed() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-publish");
    let _keep = dir;
    let script_c = vec![0x58];
    let pays = SH_MEGAKEY_MIN_FKS - 1;
    let header0 = header_at(0, Fk::NULL, None);
    let genesis = tx_at(
        0,
        0xd0,
        vec![coinbase_in(0)],
        vec![OutputRecord::unspent(COIN, script_c.clone())],
    );
    q.set_genesis_coinbase_txid(genesis.tx.txid);
    let prev0 = q
        .connect_block(Height(0), &header0, &[genesis])
        .expect("genesis connects");
    let mut fund_outs = Vec::with_capacity(pays as usize);
    for _ in 0..pays {
        fund_outs.push(OutputRecord::unspent(COIN, vec![0x53]));
    }
    let fund = tx_at(0, 0xd1, vec![coinbase_in(1)], fund_outs);
    let fund_txid = fund.tx.txid;
    let mut txs = Vec::with_capacity(pays as usize + 1);
    txs.push(fund);
    for i in 1..=pays {
        txs.push(tx_at(
            i,
            0xd1,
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
            vec![OutputRecord::unspent(COIN, script_c.clone())],
        ));
    }
    let header1 = header_at(1, prev0, Some(header0.hash));
    q.connect_block(Height(1), &header1, &txs)
        .expect("short key connects");
    let sh_c = script_hash(&script_c);
    assert_eq!(
        q.store.scripthash.create_count(&sh_c).unwrap(),
        SH_MEGAKEY_MIN_FKS,
        "genesis plus the later pays meet the create floor"
    );

    let sh_h = script_hash(&[0x59]);
    let fks: Vec<Fk> = (1..=u64::from(SH_MEGAKEY_MIN_FKS)).map(Fk).collect();
    let n = fks.len() as u32;
    q.store
        .scripthash
        .install_history(
            &sh_h,
            &fks,
            n,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: n,
                funded_txo_count: 0,
                funded_txo_sum: 0,
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect("a finished key is already ver=3");
    assert_eq!(meta_ver(&q), 31, "install does not publish the schema");

    q.index_sh_spends()
        .expect("promotion publishes the existing page");
    assert_eq!(meta_ver(&q), 32);
    assert!(
        q.store.scripthash.history_stats(&sh_c).unwrap().is_none(),
        "256 history rows stay create-only"
    );
    assert!(q.store.scripthash.history_stats(&sh_h).unwrap().is_some());
}

fn install_floor_history(q: &rbitcoin_query::Query, built: &Built) {
    let fks: Vec<Fk> = built.payer_txids.iter().map(|id| fk_of(q, id)).collect();
    let n = fks.len() as u32;
    let coin = i64::try_from(COIN).unwrap();
    q.store
        .scripthash
        .install_history(
            &built.sh_a,
            &fks,
            n,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: coin * i64::from(n),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect("history page without a schema publish");
}

struct ClearInstallHook;
impl Drop for ClearInstallHook {
    fn drop(&mut self) {
        rbitcoin_query::sh_promote::set_history_install_hook(None);
        rbitcoin_query::sh_promote::set_history_row_hook(None);
    }
}

/// The resume pass saw a ver=3 page, then a rebuild emptied it before meta
/// moved. Schema stays 31.
#[test]
fn history_publish_skips_a_wiped_history_page() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-wiped-publish");
    let _keep = dir;
    let _clear = ClearInstallHook;
    let built = connect_floor(&q);
    install_floor_history(&q, &built);
    assert_eq!(meta_ver(&q), 31, "install does not publish the schema");
    let q_ptr = &q as *const rbitcoin_query::Query;
    rbitcoin_query::sh_promote::set_history_install_hook(Some(Box::new(move || {
        // SAFETY: `q` outlives the hook. The hook runs on this thread, only
        // during `index_sh_spends`, and `ClearInstallHook` clears it first.
        let q = unsafe { &*q_ptr };
        q.store
            .scripthash
            .reinit_empty_for_cold_materialize()
            .expect("wipe");
    })));
    q.index_sh_spends().expect("resume after the wipe");
    assert_eq!(
        meta_ver(&q),
        31,
        "a wiped history page does not publish schema 32"
    );
    assert!(q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .is_none());
}

/// Connect can mark the index degraded while promotion waits for the
/// appender. The pass must not publish meta 32 onto that index.
#[test]
fn history_publish_skips_when_the_index_is_degraded() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-degraded-publish");
    let _keep = dir;
    let _clear = ClearInstallHook;
    let built = connect_floor(&q);
    install_floor_history(&q, &built);
    assert_eq!(meta_ver(&q), 31, "install does not publish the schema");
    let q_ptr = &q as *const rbitcoin_query::Query;
    rbitcoin_query::sh_promote::set_history_install_hook(Some(Box::new(move || {
        // SAFETY: `q` outlives the hook. The hook runs on this thread, only
        // during `index_sh_spends`, and `ClearInstallHook` clears it first.
        let q = unsafe { &*q_ptr };
        q.mark_sh_degraded("promotion raced a fault");
    })));
    q.index_sh_spends().expect("degraded resume writes nothing");
    assert!(q.sh_degraded(), "the fault stays degraded");
    assert_eq!(
        meta_ver(&q),
        31,
        "a degraded index does not publish schema 32"
    );
    assert!(q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .is_some());
}

/// A packed history page whose newest row only spends this script still
/// publishes schema 32. The page has no key, and that tx's outputs do not
/// pay the script.
#[test]
fn history_publish_keeps_a_packed_spend_only_tail() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-packed-spend");
    let _keep = dir;
    let built = connect_floor(&q);
    let script_f = vec![0x53];
    let payer_txid = built.payer_txids[0];
    let payer_fk = fk_of(&q, &payer_txid);
    let spend = tx_at(
        1,
        0xee,
        vec![InputRecord {
            prev_txid: payer_txid,
            parent: rbitcoin_store::InputParent::Prevout {
                create_fk: payer_fk,
                vout: 0,
            },
            sequence: u32::MAX,
            script_sig: vec![0xee],
            witness: vec![],
        }],
        vec![OutputRecord::unspent(COIN, script_f)],
    );
    let header2 = header_at(2, built.tip_fk, Some(built.tip_hash));
    let h2 = q
        .connect_block(
            Height(2),
            &header2,
            &[
                tx_at(
                    0,
                    0xee,
                    vec![coinbase_in(2)],
                    vec![OutputRecord::unspent(COIN, vec![0x61])],
                ),
                spend,
            ],
        )
        .expect("spend block connects");
    let spend_fk = *q
        .store
        .header_txs
        .get_list(h2)
        .unwrap()
        .expect("spend body")
        .get(1)
        .expect("the spend follows the coinbase");
    let mut fks: Vec<Fk> = built.payer_txids.iter().map(|id| fk_of(&q, id)).collect();
    assert!(spend_fk.0 > fks.last().expect("payer").0);
    fks.push(spend_fk);
    let n = fks.len() as u32;
    let creates = n - 1;
    let coin = i64::try_from(COIN).unwrap();
    q.store
        .scripthash
        .install_history(
            &built.sh_a,
            &fks,
            creates,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: n,
                funded_txo_count: creates,
                funded_txo_sum: coin * i64::from(creates),
                spent_txo_count: 1,
                spent_txo_sum: coin,
            },
            None,
        )
        .expect("history page ending in a spend");
    assert_eq!(meta_ver(&q), 31, "install does not publish the schema");
    q.store
        .scripthash
        .seal_ingest()
        .expect("seal the history key");
    let mut prev_fk = h2;
    let mut prev_hash = header2.hash;
    for i in 0..7u32 {
        let height = 3 + i;
        let header = header_at(height, prev_fk, Some(prev_hash));
        prev_fk = q
            .connect_block(
                Height(height),
                &header,
                &[tx_at(
                    0,
                    0x70 + i as u8,
                    vec![coinbase_in(height)],
                    vec![OutputRecord::unspent(COIN, vec![0x70 + i as u8])],
                )],
            )
            .expect("filler block");
        prev_hash = header.hash;
        q.store.scripthash.seal_ingest().expect("seal a filler");
    }
    assert!(
        q.store.scripthash.ovf_l1.lock().unwrap().is_some(),
        "the sealed heads compacted into a packed home"
    );
    let mut on_keyed_head = false;
    q.store
        .scripthash
        .for_each_head(|key, _| {
            if *key == built.sh_a {
                on_keyed_head = true;
            }
            Ok(())
        })
        .unwrap();
    assert!(
        !on_keyed_head,
        "the history key is only visible as a packed extent"
    );
    q.index_sh_spends()
        .expect("resume publishes the packed page");
    assert_eq!(
        meta_ver(&q),
        32,
        "a packed spend-only tail still publishes schema 32"
    );
}

/// A packed ver=3 page that a rebuild wiped is not an error and does not
/// publish schema 32.
#[test]
fn history_publish_skips_a_wiped_packed_page() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-wiped-packed");
    let _keep = dir;
    let _clear = ClearInstallHook;
    let built = connect_floor(&q);
    install_floor_history(&q, &built);
    assert_eq!(meta_ver(&q), 31, "install does not publish the schema");
    q.store
        .scripthash
        .seal_ingest()
        .expect("seal the history key");
    let mut prev_fk = built.tip_fk;
    let mut prev_hash = built.tip_hash;
    for i in 0..7u32 {
        let height = 2 + i;
        let header = header_at(height, prev_fk, Some(prev_hash));
        prev_fk = q
            .connect_block(
                Height(height),
                &header,
                &[tx_at(
                    0,
                    0x80 + i as u8,
                    vec![coinbase_in(height)],
                    vec![OutputRecord::unspent(COIN, vec![0x80 + i as u8])],
                )],
            )
            .expect("filler block");
        prev_hash = header.hash;
        q.store.scripthash.seal_ingest().expect("seal a filler");
    }
    assert!(q.store.scripthash.ovf_l1.lock().unwrap().is_some());
    let q_ptr = &q as *const rbitcoin_query::Query;
    rbitcoin_query::sh_promote::set_history_install_hook(Some(Box::new(move || {
        // SAFETY: `q` outlives the hook. The hook runs on this thread, only
        // during `index_sh_spends`, and `ClearInstallHook` clears it first.
        let q = unsafe { &*q_ptr };
        q.store
            .scripthash
            .reinit_empty_for_cold_materialize()
            .expect("wipe");
    })));
    q.index_sh_spends()
        .expect("a wiped packed page does not fail the pass");
    assert_eq!(
        meta_ver(&q),
        31,
        "a wiped packed page does not publish schema 32"
    );
}

/// A ver=3 page is already on disk and another key is only a candidate.
/// No watermark means this pass does not scan, and the existing page still
/// publishes schema 32.
#[test]
fn history_publish_runs_when_a_candidate_has_no_watermark() {
    let (dir, q) =
        rbitcoin_query::testutil::tiny_query_labeled("sh-history-candidate-no-watermark");
    let _keep = dir;
    let built = connect_floor(&q);
    let header = header_at(2, built.tip_fk, Some(built.tip_hash));
    q.connect_block(
        Height(2),
        &header,
        &[tx_at(
            0,
            0xdd,
            vec![coinbase_in(2)],
            vec![OutputRecord::unspent(COIN, vec![0x54])],
        )],
    )
    .expect("script D reaches the floor");
    assert!(
        q.store.scripthash.create_count(&built.sh_d).unwrap() >= SH_MEGAKEY_MIN_FKS,
        "script D is a candidate"
    );
    install_floor_history(&q, &built);
    assert_eq!(meta_ver(&q), 31, "install does not publish the schema");
    q.set_sh_indexed_through_height(None);
    q.index_sh_spends()
        .expect("no watermark still publishes the existing page");
    assert_eq!(
        meta_ver(&q),
        32,
        "an existing history page is published before the scan is skipped"
    );
    assert!(
        q.store
            .scripthash
            .history_stats(&built.sh_d)
            .unwrap()
            .is_none(),
        "the candidate is not installed on this pass"
    );
}

/// Shutdown is observed between installs. A key not yet written stays
/// create-only, and the next start resumes it.
#[test]
fn history_upgrade_stops_before_install() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-stop-install");
    let _keep = dir;
    let _clear = ClearInstallHook;
    let built = connect_floor(&q);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_hook = std::sync::Arc::clone(&stop);
    rbitcoin_query::sh_promote::set_history_row_hook(Some(Box::new(move || {
        stop_hook.store(true, std::sync::atomic::Ordering::Relaxed);
    })));
    q.index_sh_spends_until(&stop)
        .expect("stop returns before the install");
    assert!(
        q.store
            .scripthash
            .history_stats(&built.sh_a)
            .unwrap()
            .is_none(),
        "stop leaves the key create-only"
    );
    assert_eq!(meta_ver(&q), 31);
}

/// The first anchor is taken before tip entry sets the watermark. The pass
/// must not then read the whole chain while it holds the appender.
#[test]
fn history_upgrade_does_not_scan_under_the_appender_with_no_watermark() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-no-watermark");
    let _keep = dir;
    let _clear = ClearInstallHook;
    let built = connect_floor(&q);
    let tip = q
        .sh_indexed_through_height()
        .expect("the floor block is indexed");
    q.set_sh_indexed_through_height(None);
    let q_ptr = &q as *const rbitcoin_query::Query;
    rbitcoin_query::sh_promote::set_history_install_hook(Some(Box::new(move || {
        // SAFETY: `q` outlives the hook. The hook runs on this thread, only
        // during `index_sh_spends`, and `ClearInstallHook` clears it first.
        let q = unsafe { &*q_ptr };
        q.set_sh_indexed_through_height(Some(tip));
    })));
    q.index_sh_spends()
        .expect("no watermark means this start installs nothing");
    assert!(
        q.store
            .scripthash
            .history_stats(&built.sh_a)
            .unwrap()
            .is_none(),
        "the chain scan stays off the appender"
    );
    assert_eq!(meta_ver(&q), 31);
}

/// Disconnect in the same window must not rewrite the history page either.
#[test]
fn history_page_without_the_schema_refuses_the_disconnect() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-crash-unlink");
    let _keep = dir;
    let built = connect_floor(&q);
    let fks: Vec<Fk> = built.payer_txids.iter().map(|id| fk_of(&q, id)).collect();
    let n = fks.len() as u32;
    let coin = i64::try_from(COIN).unwrap();
    q.store
        .scripthash
        .install_history(
            &built.sh_a,
            &fks,
            n,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: coin * i64::from(n),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect("history page without a schema publish");
    q.store.scripthash.forget_history_live();
    q.disconnect_tip().expect("tip disconnects");
    let reason = q.sh_degraded_reason().unwrap_or_default();
    let needle = rbitcoin_store::scripthash_pages::SH_HISTORY_APPEND_NEEDS_DELTA;
    assert!(
        reason.contains(needle),
        "disconnect refuses the history key: {reason}"
    );
    let stats = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("the history page is unchanged");
    assert_eq!(stats.tx_count, n);
    assert_eq!(stats.funded_txo_count, n);
    assert_eq!(stats.spent_txo_count, 0);
}

/// The same window, when the block only spends the history key. That spend
/// is not a create record, so the plain append would succeed and the
/// watermark would move. The spend still has to refuse.
#[test]
fn history_page_without_the_schema_refuses_a_spend_only_block() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-crash-spend");
    let _keep = dir;
    let built = connect_floor(&q);
    let fks: Vec<Fk> = built.payer_txids.iter().map(|id| fk_of(&q, id)).collect();
    let n = fks.len() as u32;
    let coin = i64::try_from(COIN).unwrap();
    q.store
        .scripthash
        .install_history(
            &built.sh_a,
            &fks,
            n,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: coin * i64::from(n),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect("history page without a schema publish");
    assert!(
        q.store.scripthash.history_marked(),
        "the install leaves a mark for the next process"
    );
    let utxo = q.store.path().join("scripthash.utxo");
    assert!(
        utxo.is_file(),
        "the utxo side file exists once history is marked"
    );
    let len = std::fs::metadata(&utxo).unwrap().len();
    assert!(
        len >= rbitcoin_store::scripthash_layout::SH_PREFIX_PAGE as u64,
        "the history mark is preceded by a SHAL scripthash.utxo, len {len}"
    );
    q.store.scripthash.forget_history_live();
    let spend = tx_at(
        9,
        0xce,
        vec![InputRecord {
            prev_txid: *built.payer_txids.last().expect("a payer"),
            parent: rbitcoin_store::InputParent::Prevout {
                create_fk: Fk(1),
                vout: 0,
            },
            sequence: u32::MAX,
            script_sig: vec![0xce],
            witness: vec![],
        }],
        vec![OutputRecord::unspent(COIN, vec![0x55])],
    );
    let header2 = header_at(2, built.tip_fk, Some(built.tip_hash));
    let coinbase = tx_at(
        0,
        0xce,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, vec![0x55])],
    );
    let res = q.connect_block(Height(2), &header2, &[coinbase, spend]);
    let reason = q.sh_degraded_reason().unwrap_or_default();
    let err = res.err().map(|e| e.to_string()).unwrap_or_default();
    let needle = rbitcoin_store::scripthash_pages::SH_HISTORY_APPEND_NEEDS_DELTA;
    assert!(
        reason.contains(needle) || err.contains(needle),
        "a spend-only block refuses the history key: reason={reason} err={err}"
    );
    assert_eq!(
        q.sh_indexed_through_height(),
        Some(1),
        "the watermark does not move past the refused spend"
    );
    let stats = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("the history page is unchanged");
    assert_eq!(stats.tx_count, n);
    assert_eq!(stats.spent_txo_count, 0);
}

/// A promoted key stays a history list after a reorg leaves it under the
/// extent floor. A key that was never promoted still cannot be installed short.
#[test]
fn history_install_rewrites_a_promoted_key_below_the_floor() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-short");
    let _keep = dir;
    let built = connect_floor(&q);
    let fks: Vec<Fk> = built.payer_txids.iter().map(|id| fk_of(&q, id)).collect();
    let n = fks.len() as u32;
    let coin = i64::try_from(COIN).unwrap();
    q.store
        .scripthash
        .install_history(
            &built.sh_a,
            &fks,
            n,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: coin * i64::from(n),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect("promoted list");
    let one = vec![fks[0]];
    q.store
        .scripthash
        .install_history(
            &built.sh_a,
            &one,
            1,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: 1,
                funded_txo_count: 1,
                funded_txo_sum: coin,
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect("a promoted key may shrink under the floor");
    let stats = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("still ver=3");
    assert_eq!(stats.tx_count, 1);
    let fresh = [0x22u8; 32];
    let err = q
        .store
        .scripthash
        .install_history(
            &fresh,
            &one,
            1,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: 1,
                funded_txo_count: 1,
                funded_txo_sum: coin,
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect_err("a new key stays at the floor");
    let msg = err.to_string();
    assert!(
        msg.contains("below the extent floor"),
        "new short list is refused: {msg}"
    );
}

/// A read that faults while a freeze rewrites pages must not mark the index
/// degraded. The caller's guard is already stale.
#[test]
fn history_read_during_a_freeze_does_not_degrade() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-freeze-read");
    let _keep = dir;
    q.prove_sh_read_across_freeze_does_not_degrade();
}

/// A new process with a ver=3 page and meta still 31 refuses the next block
/// instead of dropping that key's rows and moving the watermark.
#[test]
fn history_page_without_the_schema_refuses_the_next_block() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-crash");
    let _keep = dir;
    let built = connect_floor(&q);
    let fks: Vec<Fk> = built.payer_txids.iter().map(|id| fk_of(&q, id)).collect();
    let n = fks.len() as u32;
    let coin = i64::try_from(COIN).unwrap();
    q.store
        .scripthash
        .install_history(
            &built.sh_a,
            &fks,
            n,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: coin * i64::from(n),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect("history page without a schema publish");
    assert_eq!(meta_ver(&q), 31);
    q.store.scripthash.forget_history_live();
    assert!(!q.store.scripthash.history_live());

    let pay = tx_at(
        4,
        0xcf,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, vec![0x51])],
    );
    let header2 = header_at(2, built.tip_fk, Some(built.tip_hash));
    let res = q.connect_block(Height(2), &header2, &[pay]);
    let reason = q.sh_degraded_reason().unwrap_or_default();
    let err = res.err().map(|e| e.to_string()).unwrap_or_default();
    let needle = rbitcoin_store::scripthash_pages::SH_HISTORY_APPEND_NEEDS_DELTA;
    assert!(
        reason.contains(needle) || err.contains(needle),
        "the plain append refuses the history key: reason={reason} err={err}"
    );
    assert_eq!(
        q.sh_indexed_through_height(),
        Some(1),
        "the watermark does not move past the refused block"
    );
    let stats = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("the history page is unchanged");
    assert_eq!(stats.tx_count, n);
}

/// Confirm a spend of A's last payer without letting write-behind apply it.
/// The spend pays a different script, so A gains a spend-only row.
fn queue_spend_only(q: &rbitcoin_query::Query, built: &Built) -> [u8; 32] {
    let spend = tx_at(
        9,
        0xce,
        vec![InputRecord {
            prev_txid: *built.payer_txids.last().expect("a payer"),
            parent: rbitcoin_store::InputParent::Prevout {
                create_fk: Fk(1),
                vout: 0,
            },
            sequence: u32::MAX,
            script_sig: vec![0xce],
            witness: vec![],
        }],
        vec![OutputRecord::unspent(COIN, vec![0x55])],
    );
    let spend_txid = spend.tx.txid;
    let header2 = header_at(2, built.tip_fk, Some(built.tip_hash));
    let coin2 = tx_at(
        0,
        0xce,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, vec![0x55])],
    );
    q.commit_class_a_only(&header2, &[coin2, spend])
        .expect("queued spend archives");
    q.confirm_block(Height(2), &header2.hash)
        .expect("queued spend confirms");
    spend_txid
}

/// A spender already confirmed above the watermark stays out of the promotion
/// scan. Connect appends it once the job runs.
#[test]
fn history_upgrade_leaves_a_queued_spender() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-queued-scan");
    let _keep = dir;
    let built = connect_floor(&q);
    let spend_txid = queue_spend_only(&q, &built);
    q.index_sh_spends()
        .expect("promotion while the spend is queued");
    let stats = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("ver=3 header");
    assert_eq!(stats.tx_count, SH_MEGAKEY_MIN_FKS);
    assert_eq!(stats.spent_txo_count, 0);
    q.apply_sh_pending().expect("queued spend applies");
    assert!(!q.sh_degraded(), "the append is a forward suffix");
    let spend_fk = fk_of(&q, &spend_txid);
    let mut want: Vec<Fk> = built.payer_txids.iter().map(|id| fk_of(&q, id)).collect();
    want.push(spend_fk);
    assert_eq!(q.store.scripthash.create_fks(&built.sh_a).unwrap(), want);
    let applied = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("header after the queued spend");
    let coin = i64::try_from(COIN).unwrap();
    assert_eq!(applied.tx_count, SH_MEGAKEY_MIN_FKS + 1);
    assert_eq!(applied.funded_txo_count, SH_MEGAKEY_MIN_FKS);
    assert_eq!(applied.spent_txo_count, 1);
    assert_eq!(applied.spent_txo_sum, coin);
}

/// A block archived before the block it follows has lower fks. Promotion
/// of the later-archived parent sees an ordered list. Confirming the early
/// block must not splice that fk into the list: newest-first seek treats
/// the tail as the newest rows, and a carried checkpoint would hide the coin.
/// The chain confirm stands. The history apply degrades and leaves the page.
#[test]
fn history_upgrade_refuses_a_lower_fk_than_the_tail() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-low-fk");
    let _keep = dir;
    let script_a = vec![0x51];
    let script_f = vec![0x53];
    let payers = SH_MEGAKEY_MIN_FKS;
    let header0 = header_at(0, Fk::NULL, None);
    let genesis = tx_at(
        0,
        0xcb,
        vec![coinbase_in(0)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    q.set_genesis_coinbase_txid(genesis.tx.txid);
    let prev0 = q
        .connect_block(Height(0), &header0, &[genesis])
        .expect("genesis");
    let header1 = header_at(1, prev0, Some(header0.hash));
    let h1 = q
        .commit_class_a_only(&header1, &[])
        .expect("height 1 header");
    let early = tx_at(
        7,
        0xce,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    let header2 = header_at(2, h1, Some(header1.hash));
    let h2 = q
        .commit_class_a_only(&header2, &[early])
        .expect("early block archives");
    let body = q
        .store
        .header_txs
        .get_list(h2)
        .unwrap()
        .expect("early body");
    let early_fk = *body.first().expect("the coinbase is archived");

    let mut fund_outs = Vec::with_capacity(payers as usize);
    for _ in 0..payers {
        fund_outs.push(OutputRecord::unspent(COIN, script_f.clone()));
    }
    let fund = tx_at(0, 0xcc, vec![coinbase_in(1)], fund_outs);
    let fund_txid = fund.tx.txid;
    let mut txs = vec![fund];
    for i in 1..=payers {
        txs.push(tx_at(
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
            vec![OutputRecord::unspent(COIN, script_a.clone())],
        ));
    }
    q.connect_block(Height(1), &header1, &txs)
        .expect("parent block connects");
    let sh_a = script_hash(&script_a);
    q.index_sh_spends()
        .expect("promotion before the early block");
    let before = q
        .store
        .scripthash
        .history_stats(&sh_a)
        .unwrap()
        .expect("ver=3");
    assert_eq!(before.tx_count, payers);
    assert!(q
        .store
        .scripthash
        .create_fks(&sh_a)
        .unwrap()
        .iter()
        .all(|fk| fk.0 > early_fk.0));
    q.confirm_block(Height(2), &header2.hash)
        .expect("early block confirms");
    q.apply_sh_pending().expect("the refused suffix settles");
    let reason = q.sh_degraded_reason().unwrap_or_default();
    assert!(
        reason.contains("not a forward suffix"),
        "a lower fk is not merged into the ordered list: {reason}"
    );
    assert_eq!(
        q.sh_indexed_through_height(),
        Some(1),
        "the watermark stays on the parent"
    );
    let list = q.store.scripthash.create_fks(&sh_a).unwrap();
    assert!(
        !list.contains(&early_fk),
        "the early block is not spliced into fk order"
    );
    let after = q
        .store
        .scripthash
        .history_stats(&sh_a)
        .unwrap()
        .expect("header after the refusal");
    assert_eq!(after.tx_count, payers);
    assert_eq!(after.funded_txo_count, payers);
}

/// Startup cut the tip under a ver=3 page. The header still counts the cut
/// block. Open must not serve those totals, and a later re-archive must not
/// add the same delta again.
#[test]
fn open_clamp_degrades_when_history_includes_the_cut_tip() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-open-clamp");
    let _keep = dir;
    let (sh, _payers, _first_live) = connect_pinned_megakey(&q, 200);
    q.index_sh_spends().expect("promotion");
    assert!(q.store.scripthash.history_marked());
    let tip = q.tip_height().expect("tip").0;
    assert!(tip > 3, "the spend sits above the payer block");
    let before = q
        .store
        .scripthash
        .history_stats(&sh)
        .unwrap()
        .expect("ver=3 header before the cut");
    assert!(before.spent_txo_count > 0, "the header counted the spend");
    if let Some(aged) = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(10)) {
        *q.sh.last_durable.lock().unwrap() = aged;
    }
    q.advance_sh_include_hwm()
        .expect("durable inclusion watermark");
    let hwm = q.store.scripthash.include_hwm();
    let write = rbitcoin_store::ClassCWrite::new();
    let mut report = rbitcoin_store::integrity::TipRevalidateReport::default();
    q.store
        .shrink_tip_to(&write, Some(2), &mut report)
        .expect("cut the spend and the blocks above it");
    assert!(report.tip_shrunk);
    let cap = q.store.fence_max_connected_fk();
    assert!(
        hwm > cap,
        "the cut block is still inside the inclusion watermark: hwm={hwm} cap={cap}"
    );
    let still = q
        .store
        .scripthash
        .history_stats(&sh)
        .unwrap()
        .expect("shrink leaves the ver=3 page");
    assert_eq!(still.spent_txo_count, before.spent_txo_count);
    q.recover_sh_writebehind().expect("open clamp settles");
    let reason = q.sh_degraded_reason().unwrap_or_default();
    assert!(
        reason.contains("history pages"),
        "a ver=3 header above the cut tip is not served: {reason}"
    );
    assert!(!q.sh_history_available());
    assert_eq!(q.sh_unavailable_message(), "scripthash index rebuilding");
    let after = q
        .store
        .scripthash
        .history_stats(&sh)
        .unwrap()
        .expect("the page is left for rebuild");
    assert_eq!(after.spent_txo_count, before.spent_txo_count);
    assert_eq!(q.tip_height().map(|h| h.0), Some(2));
}

fn header_salted(h: u32, prev: Fk, parent_hash: [u8; 32], salt: u8) -> HeaderRecord {
    let mut header = header_at(h, prev, Some(parent_hash));
    header.merkle_root[5] = salt;
    header.hash = rbitcoin_store::block_header_hash(
        header.version,
        &parent_hash,
        &header.merkle_root,
        header.timestamp,
        header.bits,
        header.nonce,
    );
    header
}

fn payers_of(mark: u8, script_a: &[u8], script_f: &[u8], height: u32) -> Vec<TxApply> {
    let payers = SH_MEGAKEY_MIN_FKS;
    let mut fund_outs = Vec::with_capacity(payers as usize);
    for _ in 0..payers {
        fund_outs.push(OutputRecord::unspent(COIN, script_f.to_vec()));
    }
    let fund = tx_at(0, mark, vec![coinbase_in(height)], fund_outs);
    let fund_txid = fund.tx.txid;
    let mut txs = vec![fund];
    for i in 1..=payers {
        txs.push(tx_at(
            i,
            mark,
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
            vec![OutputRecord::unspent(COIN, script_a.to_vec())],
        ));
    }
    txs
}

/// The unlocked scan reads one height from a fork, then the pin header is
/// restored. The install has to rescan. The fork's rows stay off the list.
#[test]
fn history_upgrade_discards_a_fork_read_before_install() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-aba");
    let _keep = dir;
    struct ClearHook;
    impl Drop for ClearHook {
        fn drop(&mut self) {
            rbitcoin_query::sh_promote::set_history_scan_hook(None);
        }
    }
    let _clear = ClearHook;

    let script_a = vec![0x51];
    let script_f = vec![0x53];
    let header0 = header_at(0, Fk::NULL, None);
    let genesis = tx_at(
        0,
        0xcb,
        vec![coinbase_in(0)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    q.set_genesis_coinbase_txid(genesis.tx.txid);
    let prev0 = q
        .connect_block(Height(0), &header0, &[genesis])
        .expect("genesis");
    let txs1 = payers_of(0xcc, &script_a, &script_f, 1);
    let a_txid = txs1.last().expect("payer").tx.txid;
    let header1 = header_at(1, prev0, Some(header0.hash));
    let tip1 = q
        .connect_block(Height(1), &header1, &txs1)
        .expect("chain A height 1");
    let tx2 = tx_at(
        3,
        0xcf,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    let header2 = header_at(2, tip1, Some(header1.hash));
    q.connect_block(Height(2), &header2, std::slice::from_ref(&tx2))
        .expect("chain A height 2");
    let a_fk = fk_of(&q, &a_txid);

    let txs_b = payers_of(0xdd, &script_a, &script_f, 1);
    let b_txid = txs_b.last().expect("fork payer").tx.txid;
    let header_b = header_salted(1, prev0, header0.hash, 0xdd);

    let phase = std::cell::Cell::new(0u8);
    let q_ptr = &q as *const rbitcoin_query::Query;
    rbitcoin_query::sh_promote::set_history_scan_hook(Some(Box::new(move |h| {
        // SAFETY: `q` outlives the hook. The hook runs on this thread, only
        // during `index_sh_spends`, and `ClearHook` clears it before `q` drops.
        let q = unsafe { &*q_ptr };
        if h == 1 && phase.get() == 0 {
            phase.set(1);
            q.disconnect_tip().expect("drop A height 2");
            q.disconnect_tip().expect("drop A height 1");
            q.connect_block(Height(1), &header_b, &txs_b)
                .expect("fork height 1");
        } else if h == 2 && phase.get() == 1 {
            phase.set(2);
            q.disconnect_tip().expect("drop the fork");
            q.connect_block(Height(1), &header1, &txs1)
                .expect("restore A height 1");
            q.connect_block(Height(2), &header2, std::slice::from_ref(&tx2))
                .expect("restore A height 2");
        }
    })));
    q.index_sh_spends().expect("promotion rescans");
    assert!(!q.sh_degraded(), "the rescan installs chain A");
    let sh_a = script_hash(&script_a);
    let list = q.store.scripthash.create_fks(&sh_a).unwrap();
    assert!(list.contains(&a_fk), "chain A stays on the list");
    let b_fk = q
        .store
        .get_fk_by_txid(&b_txid)
        .unwrap()
        .expect("the fork tx was archived");
    assert!(!list.contains(&b_fk), "the fork read is not installed");
}

/// A suffix scan records a spend of an output created in the prefix.
#[test]
fn history_upgrade_suffix_scan_keeps_an_earlier_spend() {
    rbitcoin_query::sh_promote::prove_history_suffix_keeps_an_earlier_spend();
}

/// Tip stats and the newest page include a spend-only row that is still queued.
/// The durable header stays at the watermark until write-behind applies it.
#[test]
fn history_read_includes_a_queued_spend() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-queued-read");
    let _keep = dir;
    let built = connect_floor(&q);
    q.index_sh_spends().expect("promotion");
    let spend_txid = queue_spend_only(&q, &built);
    let spend_fk = fk_of(&q, &spend_txid);
    let durable = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("durable header");
    assert_eq!(durable.spent_txo_count, 0);
    assert_eq!(durable.tx_count, SH_MEGAKEY_MIN_FKS);
    let chain = q.scripthash_chain_stats(&built.sh_a).unwrap();
    let coin = i64::try_from(COIN).unwrap();
    assert_eq!(chain.tx_count, SH_MEGAKEY_MIN_FKS + 1);
    assert_eq!(chain.spent_txo_count, 1);
    assert_eq!(chain.spent_txo_sum, coin);
    assert_eq!(
        q.scripthash_balance(&built.sh_a).unwrap().confirmed,
        chain.funded_txo_sum - chain.spent_txo_sum
    );
    let view = q.pin_sh_chain_view().unwrap().expect("visible tip");
    assert_eq!(view.height.0, 2);
    let mut filter = rbitcoin_query::HistoryFilter::esplora_chain_page(None);
    filter.limit = Some(1);
    let page = q
        .scripthash_history_summary_filtered_in(&built.sh_a, &filter, &view)
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].tx_fk, spend_fk);
    let mut walk = rbitcoin_query::scripthash::ShHistoryWalk::new(&built.sh_a, &view, 64);
    let mut walked = Vec::new();
    while let Some(rows) = walk.next_rows(&q).expect("history walk") {
        walked.extend(rows);
    }
    assert!(
        walked.iter().any(|row| row.tx_fk == spend_fk),
        "the unix-socket walk includes the queued spend"
    );
    q.apply_sh_pending().expect("queued spend applies");
    assert!(!q.sh_degraded());
    let applied = q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .expect("header caught up");
    assert_eq!(applied.tx_count, SH_MEGAKEY_MIN_FKS + 1);
    assert_eq!(applied.spent_txo_count, 1);
    assert_eq!(applied.spent_txo_sum, coin);
}

/// A start that finds the history mark and no `scripthash.utxo` degrades.
/// Open stays `Ok`. The serve is 503, not a `NONE` checkpoint.
#[test]
fn history_mark_without_the_utxo_file_degrades() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-utxo-missing");
    let n = SH_MEGAKEY_MIN_FKS;
    let fks: Vec<Fk> = (1..=u64::from(n)).map(Fk).collect();
    let key = [0x71u8; 32];
    q.store
        .scripthash
        .install_history(
            &key,
            &fks,
            n,
            &rbitcoin_store::scripthash_pages::ShHistoryStats {
                tx_count: n,
                funded_txo_count: n,
                funded_txo_sum: i64::from(n),
                spent_txo_count: 0,
                spent_txo_sum: 0,
            },
            None,
        )
        .expect("history mark");
    assert!(q.store.scripthash.history_marked());
    let utxo = dir.path().join(rbitcoin_store::scripthash::SH_UTXO_FILE);
    assert!(
        utxo.is_file(),
        "install leaves the side file beside the mark"
    );
    drop(q);

    let q = rbitcoin_query::Query::open_or_create_tiny(dir.path()).expect("mark and file reopen");
    assert!(
        !q.sh_degraded(),
        "a history mark with the side file still serves"
    );
    assert!(
        q.sh_read_enter().is_some(),
        "the side file present admits a scripthash read"
    );
    drop(q);

    std::fs::remove_file(&utxo).expect("drop only the side file");
    let q = rbitcoin_query::Query::open_or_create_tiny(dir.path())
        .expect("a missing side file does not Corrupt-stop open");
    assert!(
        q.sh_degraded(),
        "the history mark without scripthash.utxo degrades"
    );
    let reason = q.sh_degraded_reason().unwrap_or_default();
    assert!(
        reason.contains("scripthash.utxo"),
        "the reason names the missing file: {reason}"
    );
    assert!(!q.sh_history_available());
    assert_eq!(q.sh_unavailable_message(), "scripthash index rebuilding");
    assert!(
        q.sh_read_enter().is_none(),
        "Electrum's read gate is 503, not a successful empty list"
    );
    let stored = q
        .store
        .scripthash
        .read_utxo_checkpoint(&key)
        .expect("the history header still opens");
    assert!(
        stored.fks.is_empty(),
        "the stamped checkpoint is NONE; the query must not serve it"
    );
    let _keep = dir;
}

/// Height 1 funds a faucet. Height 2 pays `script` from 257 txs. Height 3
/// spends `spent` of those. Heights 4..=9 keep the pin on height 3.
fn connect_pinned_megakey(q: &rbitcoin_query::Query, spent: u32) -> ([u8; 32], Vec<Fk>, Fk) {
    let script = vec![0x51];
    let faucet = vec![0x53];
    let other = vec![0x61];
    let payers = SH_MEGAKEY_MIN_FKS;
    let header0 = header_at(0, Fk::NULL, None);
    let genesis = tx_at(
        0,
        0xcb,
        vec![coinbase_in(0)],
        vec![OutputRecord::unspent(COIN, other.clone())],
    );
    q.set_genesis_coinbase_txid(genesis.tx.txid);
    let prev0 = q
        .connect_block(Height(0), &header0, &[genesis])
        .expect("genesis");
    let mut fund_outs = Vec::with_capacity(payers as usize);
    for _ in 0..payers {
        fund_outs.push(OutputRecord::unspent(COIN, faucet.clone()));
    }
    let fund = tx_at(0, 0xcc, vec![coinbase_in(1)], fund_outs);
    let fund_txid = fund.tx.txid;
    let header1 = header_at(1, prev0, Some(header0.hash));
    let prev1 = q.connect_block(Height(1), &header1, &[fund]).expect("fund");
    let fund_fk = fk_of(q, &fund_txid);
    let mut payer_ids = Vec::with_capacity(payers as usize);
    let mut txs = vec![tx_at(
        0,
        0xcd,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, other.clone())],
    )];
    for i in 1..=payers {
        let payer = tx_at(
            i,
            0xcd,
            vec![InputRecord {
                prev_txid: fund_txid,
                parent: rbitcoin_store::InputParent::Prevout {
                    create_fk: fund_fk,
                    vout: i - 1,
                },
                sequence: u32::MAX,
                script_sig: vec![i as u8],
                witness: vec![],
            }],
            vec![OutputRecord::unspent(COIN, script.clone())],
        );
        payer_ids.push(payer.tx.txid);
        txs.push(payer);
    }
    let header2 = header_at(2, prev1, Some(header1.hash));
    let prev2 = q.connect_block(Height(2), &header2, &txs).expect("payers");
    let payer_fks: Vec<Fk> = payer_ids.iter().map(|id| fk_of(q, id)).collect();
    let mut inputs = Vec::with_capacity(spent as usize);
    for i in 0..spent {
        inputs.push(InputRecord {
            prev_txid: payer_ids[i as usize],
            parent: rbitcoin_store::InputParent::Prevout {
                create_fk: payer_fks[i as usize],
                vout: 0,
            },
            sequence: u32::MAX,
            script_sig: vec![0xee],
            witness: vec![],
        });
    }
    let header3 = header_at(3, prev2, Some(header2.hash));
    let mut prev = q
        .connect_block(
            Height(3),
            &header3,
            &[
                tx_at(
                    0,
                    0xee,
                    vec![coinbase_in(3)],
                    vec![OutputRecord::unspent(COIN, other.clone())],
                ),
                tx_at(
                    1,
                    0xee,
                    inputs,
                    vec![OutputRecord::unspent(
                        COIN * u64::from(spent),
                        other.clone(),
                    )],
                ),
            ],
        )
        .expect("spend");
    let mut prev_hash = header3.hash;
    for h in 4..=9 {
        let header = header_at(h, prev, Some(prev_hash));
        prev = q
            .connect_block(
                Height(h),
                &header,
                &[tx_at(
                    0,
                    0x70 + h as u8,
                    vec![coinbase_in(h)],
                    vec![OutputRecord::unspent(COIN, other.clone())],
                )],
            )
            .expect("lag block");
        prev_hash = header.hash;
    }
    let first_live = payer_fks[spent as usize];
    (script_hash(&script), payer_fks, first_live)
}

/// An in-band key flips to ver=3 with the pack already on the page. The
/// install does not freeze readers.
#[test]
fn promotion_pack_stamps_in_band_on_the_flip() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-promote-pack");
    let _keep = dir;
    let _clear = ClearInstallHook;
    let spent = 200;
    let (sh, payer_fks, _first_live) = connect_pinned_megakey(&q, spent);
    let live: Vec<u64> = payer_fks[spent as usize..].iter().map(|fk| fk.0).collect();
    let saw = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saw_hook = std::sync::Arc::clone(&saw);
    let q_ptr = &q as *const rbitcoin_query::Query;
    rbitcoin_query::sh_promote::set_history_row_hook(Some(Box::new(move || {
        // SAFETY: `q` outlives the hook. The hook runs on this thread, only
        // during `index_sh_spends`, and `ClearInstallHook` clears it first.
        let q = unsafe { &*q_ptr };
        assert!(
            q.sh_read_enter().is_some(),
            "promotion installs without freezing readers"
        );
        saw_hook.store(true, std::sync::atomic::Ordering::Relaxed);
    })));
    q.index_sh_spends().expect("promotion");
    assert!(
        saw.load(std::sync::atomic::Ordering::Relaxed),
        "the install hook ran"
    );
    assert!(q.store.scripthash.history_stats(&sh).unwrap().is_some());
    let stamp = q.store.scripthash.utxo_ckpt_stamp(&sh).unwrap();
    assert_eq!(stamp.height, 3, "the pin is the spend height");
    assert_eq!(stamp.len as usize, live.len());
    let packed = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    let got: Vec<u64> = packed.fks.iter().map(|fk| fk.0).collect();
    assert_eq!(got, live);
}

/// A history install that fails after the new head is visible must not free
/// the pack that head names. The index is degraded, and the next reserve
/// gets a different slab.
#[test]
fn failed_history_install_does_not_free_the_named_pack() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-install-clear");
    let _keep = dir;
    let (sh, _payers, _live) = connect_pinned_megakey(&q, 200);
    rbitcoin_store::scripthash::fail_next_history_install_clear();
    let err = q.index_sh_spends().unwrap_err();
    assert!(
        matches!(err, rbitcoin_store::StoreError::Corrupt(_)),
        "the armed install clear fails: {err}"
    );
    assert!(
        q.sh_degraded(),
        "a failed install after the head is visible marks the index degraded"
    );
    assert!(q.sh_degraded_marker_present());
    let packed = q.store.scripthash.read_utxo_checkpoint(&sh).unwrap();
    assert!(packed.ckpt_len > 1, "the live header names a pack");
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

/// `U` above `--utxo-track-max` still promotes, and the page stays `NONE`.
#[test]
fn promotion_pack_stays_none_above_the_track_ceiling() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-promote-none");
    let _keep = dir;
    let (sh, _payers, _live) = connect_pinned_megakey(&q, 200);
    q.set_utxo_track_max(1);
    q.index_sh_spends().expect("promotion");
    assert!(q.store.scripthash.history_stats(&sh).unwrap().is_some());
    assert_eq!(q.store.scripthash.utxo_ckpt_height(&sh).unwrap(), u32::MAX);
}

/// A later confirmed height whose tx fk sits below an earlier create stays
/// ver=2. The sorted row map would hide that inversion.
#[test]
fn promotion_pack_refuses_a_disordered_scan() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-promote-disorder");
    let _keep = dir;
    let script = vec![0x51];
    let faucet = vec![0x53];
    let other = vec![0x61];
    let early_header = header_at(90, Fk::NULL, None);
    let early = tx_at(
        1,
        0x51,
        vec![coinbase_in(90)],
        vec![OutputRecord::unspent(COIN, script.clone())],
    );
    let early_hfk = q
        .commit_class_a_only(&early_header, &[early])
        .expect("archive the low fk");
    let (early_fk, n) = q
        .store
        .header_txs
        .get_range(early_hfk)
        .unwrap()
        .expect("early range");
    assert_eq!(n, 1);
    let header0 = header_at(0, Fk::NULL, None);
    let genesis = tx_at(
        0,
        0xcb,
        vec![coinbase_in(0)],
        vec![OutputRecord::unspent(COIN, other.clone())],
    );
    q.set_genesis_coinbase_txid(genesis.tx.txid);
    let prev0 = q
        .connect_block(Height(0), &header0, &[genesis])
        .expect("genesis");
    let payers = SH_MEGAKEY_MIN_FKS;
    let mut fund_outs = Vec::with_capacity(payers as usize);
    for _ in 0..payers {
        fund_outs.push(OutputRecord::unspent(COIN, faucet.clone()));
    }
    let fund = tx_at(0, 0xcc, vec![coinbase_in(1)], fund_outs);
    let fund_txid = fund.tx.txid;
    let header1 = header_at(1, prev0, Some(header0.hash));
    let prev1 = q.connect_block(Height(1), &header1, &[fund]).expect("fund");
    let fund_fk = fk_of(&q, &fund_txid);
    let mut txs = vec![tx_at(
        0,
        0xcd,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, other.clone())],
    )];
    for i in 1..=payers {
        txs.push(tx_at(
            i,
            0xcd,
            vec![InputRecord {
                prev_txid: fund_txid,
                parent: rbitcoin_store::InputParent::Prevout {
                    create_fk: fund_fk,
                    vout: i - 1,
                },
                sequence: u32::MAX,
                script_sig: vec![i as u8],
                witness: vec![],
            }],
            vec![OutputRecord::unspent(COIN, script.clone())],
        ));
    }
    let header2 = header_at(2, prev1, Some(header1.hash));
    let prev2 = q.connect_block(Height(2), &header2, &txs).expect("payers");
    let header3 = header_at(3, prev2, Some(header2.hash));
    let h3 = q
        .connect_block(
            Height(3),
            &header3,
            &[tx_at(
                0,
                0xee,
                vec![coinbase_in(3)],
                vec![OutputRecord::unspent(COIN, other)],
            )],
        )
        .expect("tail");
    let payer_fk = fk_of(&q, &txs[1].tx.txid);
    assert!(
        early_fk.0 < payer_fk.0,
        "the archived tx sits below the payer"
    );
    q.store
        .header_txs
        .put_range(&rbitcoin_store::ClassCWrite::new(), h3, early_fk, 1)
        .expect("point height 3 at the low fk");
    let sh = script_hash(&script);
    q.index_sh_spends().expect("promotion");
    assert!(
        q.store.scripthash.history_stats(&sh).unwrap().is_none(),
        "a decreasing confirmed fk stays ver=2"
    );
}
