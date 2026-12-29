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
                unordered: false,
            },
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
                unordered: false,
            },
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
                unordered: false,
            },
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
                unordered: false,
            },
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
                unordered: false,
            },
        )
        .expect("history page without a schema publish");
    assert!(
        q.store.scripthash.history_marked(),
        "the install leaves a mark for the next process"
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
                unordered: false,
            },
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
                unordered: false,
            },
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
                unordered: false,
            },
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
                unordered: false,
            },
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
/// of the later-archived parent, then connect of the early block, still
/// keeps that block on the list.
#[test]
fn history_upgrade_merges_a_lower_fk_than_the_tail() {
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
    {
        let view = q.pin_sh_chain_view().unwrap().expect("queued tip");
        let mut filter = rbitcoin_query::HistoryFilter::esplora_chain_page(None);
        filter.limit = Some(1);
        let page = q
            .scripthash_history_summary_filtered_in(&sh_a, &filter, &view)
            .unwrap();
        assert_eq!(
            page.rows.first().map(|row| row.tx_fk),
            Some(early_fk),
            "a queued lower fk is the newest row"
        );
        q.disconnect_tip()
            .expect("an unapplied lower fk disconnects");
        assert!(
            !q.sh_degraded(),
            "an unapplied row is not a bad history unlink"
        );
        assert!(
            !q.store
                .scripthash
                .create_fks(&sh_a)
                .unwrap()
                .contains(&early_fk),
            "the queued row was not on the list"
        );
        assert_eq!(
            q.store
                .scripthash
                .history_stats(&sh_a)
                .unwrap()
                .expect("still history")
                .tx_count,
            payers
        );
        q.confirm_block(Height(2), &header2.hash)
            .expect("early block confirms again");
    }
    q.apply_sh_pending().expect("early block applies");
    assert!(!q.sh_degraded(), "the lower fk merges");
    let list = q.store.scripthash.create_fks(&sh_a).unwrap();
    assert!(
        list.contains(&early_fk),
        "the early block stays on the list"
    );
    let after = q
        .store
        .scripthash
        .history_stats(&sh_a)
        .unwrap()
        .expect("header after the merge");
    assert_eq!(after.tx_count, payers + 1);
    assert_eq!(after.funded_txo_count, payers + 1);
    assert!(after.unordered, "the lower fk is not chain order");
    let view = q.pin_sh_chain_view().unwrap().expect("tip");
    let mut filter = rbitcoin_query::HistoryFilter::esplora_chain_page(None);
    filter.limit = Some(1);
    let page = q
        .scripthash_history_summary_filtered_in(&sh_a, &filter, &view)
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert_eq!(
        page.rows[0].tx_fk, early_fk,
        "the newest page is the later height"
    );
    let mut walk = rbitcoin_query::scripthash::ShHistoryWalk::new(&sh_a, &view, 64);
    let mut walked = Vec::new();
    while let Some(rows) = walk.next_rows(&q).expect("history walk") {
        walked.extend(rows);
    }
    assert_eq!(
        walked.last().map(|row| row.tx_fk),
        Some(early_fk),
        "the walk ends at the later height"
    );
    q.disconnect_tip().expect("disconnect the early block");
    assert!(!q.sh_degraded(), "a middle history row unlinks");
    assert!(
        rbitcoin_store::scripthash::sh_dirty_marked(q.store.path()),
        "the rewrite stays dirty until the tip shrink is flushed"
    );
    let list = q.store.scripthash.create_fks(&sh_a).unwrap();
    assert!(!list.contains(&early_fk), "the early block leaves the list");
    let back = q
        .store
        .scripthash
        .history_stats(&sh_a)
        .unwrap()
        .expect("the key stays history");
    assert_eq!(back.tx_count, payers);
    assert_eq!(back.funded_txo_count, payers);
}

/// A cursor from another script can have a lower fk and a later height.
/// The next page keeps rows that are older in chain order.
#[test]
fn history_page_keeps_rows_older_than_a_lower_fk_cursor() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-foreign-cursor");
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
        vec![OutputRecord::unspent(COIN, script_f.clone())],
    );
    let early_txid = early.tx.txid;
    let header2 = header_at(2, h1, Some(header1.hash));
    q.commit_class_a_only(&header2, &[early])
        .expect("early block archives");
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
    q.index_sh_spends().expect("promotion");
    let stats = q
        .store
        .scripthash
        .history_stats(&sh_a)
        .unwrap()
        .expect("ordered history");
    assert!(!stats.unordered, "this key's own fks are chain order");
    q.confirm_block(Height(2), &header2.hash)
        .expect("early block confirms");
    let newest = q
        .store
        .scripthash
        .create_fks(&sh_a)
        .unwrap()
        .last()
        .copied()
        .expect("a payer");
    let view = q.pin_sh_chain_view().unwrap().expect("tip");
    let filter = rbitcoin_query::HistoryFilter {
        after_txid: Some(early_txid),
        after_absent_keeps_older: true,
        limit: Some(1),
        order: rbitcoin_query::HistoryOrder::NewestFirst,
        ..rbitcoin_query::HistoryFilter::open()
    };
    let page = q
        .scripthash_history_summary_filtered_in(&sh_a, &filter, &view)
        .unwrap();
    assert!(page.cursor_missing, "the cursor pays the other script");
    assert_eq!(
        page.rows.first().map(|row| row.tx_fk),
        Some(newest),
        "the row older than the later height stays on the page"
    );
}

/// A queued row above the durable tail stays on the page when the cursor
/// fk is lower. The cursor pays another script at a later height.
#[test]
fn history_page_keeps_a_queued_row_older_than_a_lower_fk_cursor() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-queued-foreign");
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
    let header2 = header_at(2, h1, Some(header1.hash));
    let h2 = q
        .commit_class_a_only(&header2, &[])
        .expect("height 2 header");
    let early = tx_at(
        9,
        0xd0,
        vec![coinbase_in(3)],
        vec![OutputRecord::unspent(COIN, script_f.clone())],
    );
    let early_txid = early.tx.txid;
    let header3 = header_at(3, h2, Some(header2.hash));
    q.commit_class_a_only(&header3, &[early])
        .expect("foreign block archives first");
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
    q.index_sh_spends().expect("promotion");
    let stats = q
        .store
        .scripthash
        .history_stats(&sh_a)
        .unwrap()
        .expect("ordered history");
    assert!(!stats.unordered, "the durable list is chain order");
    let durable_max = q
        .store
        .scripthash
        .create_fks(&sh_a)
        .unwrap()
        .last()
        .copied()
        .expect("a payer");
    let queued = tx_at(
        8,
        0xcf,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    q.commit_class_a_only(&header2, &[queued])
        .expect("queued block archives after the payers");
    let queued_fk = *q
        .store
        .header_txs
        .get_list(h2)
        .unwrap()
        .expect("queued body")
        .first()
        .expect("queued coinbase");
    assert!(
        queued_fk.0 > durable_max.0,
        "the queued row is a higher suffix"
    );
    q.confirm_block(Height(2), &header2.hash)
        .expect("queued block confirms");
    q.confirm_block(Height(3), &header3.hash)
        .expect("foreign block confirms");
    let view = q.pin_sh_chain_view().unwrap().expect("queued tip");
    let newest = rbitcoin_query::HistoryFilter {
        after_txid: Some(early_txid),
        after_absent_keeps_older: true,
        limit: Some(1),
        order: rbitcoin_query::HistoryOrder::NewestFirst,
        ..rbitcoin_query::HistoryFilter::open()
    };
    let page = q
        .scripthash_history_summary_filtered_in(&sh_a, &newest, &view)
        .unwrap();
    assert!(page.cursor_missing, "the cursor pays the other script");
    assert_eq!(
        page.rows.first().map(|row| row.tx_fk),
        Some(queued_fk),
        "the queued row is older than the later height"
    );
    let forward = rbitcoin_query::HistoryFilter {
        after_txid: Some(early_txid),
        after_absent_keeps_older: true,
        limit: Some(payers as usize + 1),
        order: rbitcoin_query::HistoryOrder::HeightAsc,
        ..rbitcoin_query::HistoryFilter::open()
    };
    let page = q
        .scripthash_history_summary_filtered_in(&sh_a, &forward, &view)
        .unwrap();
    assert_eq!(
        page.rows.last().map(|row| row.tx_fk),
        Some(queued_fk),
        "the forward page keeps the queued suffix"
    );
}

/// A queued suffix is cut by chain order. A cursor on that suffix, a cursor
/// past it, and a cursor that sits in a gap of the durable list each keep a
/// different page.
#[allow(clippy::cognitive_complexity)] // one suffix, each cursor order
#[test]
fn history_page_cuts_a_queued_suffix_by_chain_order() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-queued-cut");
    let _keep = dir;
    let script_a = vec![0x51];
    let script_d = vec![0x54];
    let script_f = vec![0x53];
    let payers = SH_MEGAKEY_MIN_FKS;
    let header0 = header_at(0, Fk::NULL, None);
    let genesis = tx_at(
        0,
        0xcb,
        vec![coinbase_in(0)],
        vec![OutputRecord::unspent(COIN, script_f.clone())],
    );
    q.set_genesis_coinbase_txid(genesis.tx.txid);
    let prev0 = q
        .connect_block(Height(0), &header0, &[genesis])
        .expect("genesis");
    let header1 = header_at(1, prev0, Some(header0.hash));
    let h1 = q
        .commit_class_a_only(&header1, &[])
        .expect("height 1 header");
    let mut fund_outs = Vec::with_capacity(payers as usize);
    for _ in 0..payers {
        fund_outs.push(OutputRecord::unspent(COIN, script_f.clone()));
    }
    let fund = tx_at(0, 0xcc, vec![coinbase_in(1)], fund_outs);
    let fund_txid = fund.tx.txid;
    let mut txs = vec![fund];
    let gap = tx_at(
        1,
        0xdd,
        vec![coinbase_in(4)],
        vec![OutputRecord::unspent(COIN, script_d.clone())],
    );
    let gap_txid = gap.tx.txid;
    let first = tx_at(
        1,
        0xcc,
        vec![InputRecord {
            prev_txid: fund_txid,
            parent: rbitcoin_store::InputParent::Prevout {
                create_fk: Fk(1),
                vout: 0,
            },
            sequence: u32::MAX,
            script_sig: vec![1],
            witness: vec![],
        }],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    let first_txid = first.tx.txid;
    txs.push(first);
    txs.push(gap);
    let mut second_txid = [0u8; 32];
    let mut last_txid = [0u8; 32];
    for i in 2..=payers {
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
            vec![OutputRecord::unspent(COIN, script_a.clone())],
        );
        if i == 2 {
            second_txid = payer.tx.txid;
        }
        if i == payers {
            last_txid = payer.tx.txid;
        }
        txs.push(payer);
    }
    q.connect_block(Height(1), &header1, &txs)
        .expect("parent block connects");
    let sh_a = script_hash(&script_a);
    q.index_sh_spends().expect("promotion");
    let durable = q.store.scripthash.create_fks(&sh_a).unwrap();
    assert_eq!(
        durable.len(),
        payers as usize,
        "the gap tx is not a history row"
    );
    let oldest = durable[0];
    let newest = *durable.last().expect("a payer");
    let first_fk = q
        .store
        .get_fk_by_txid_tip(&first_txid)
        .expect("first fk")
        .expect("first payer confirmed");
    let second_fk = q
        .store
        .get_fk_by_txid_tip(&second_txid)
        .expect("second fk")
        .expect("second payer confirmed");
    assert_eq!(oldest, first_fk, "the list starts at the first payer");
    let gap_fk = q
        .store
        .get_fk_by_txid_tip(&gap_txid)
        .expect("gap fk")
        .expect("gap confirmed");
    assert!(
        first_fk.0 < gap_fk.0 && gap_fk.0 < second_fk.0,
        "the gap sits between the first two payers"
    );
    let header2 = header_at(2, h1, Some(header1.hash));
    let h2 = q
        .commit_class_a_only(&header2, &[])
        .expect("height 2 header");
    let foreign = tx_at(
        1,
        0xd1,
        vec![coinbase_in(2)],
        vec![OutputRecord::unspent(COIN, script_d.clone())],
    );
    let foreign_txid = foreign.tx.txid;
    let pay1 = tx_at(
        1,
        0xd2,
        vec![coinbase_in(5)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    let pay1_txid = pay1.tx.txid;
    let pay2 = tx_at(
        1,
        0xd3,
        vec![coinbase_in(6)],
        vec![OutputRecord::unspent(COIN, script_a.clone())],
    );
    let pay2_txid = pay2.tx.txid;
    q.commit_class_a_only(&header2, &[foreign, pay1, pay2])
        .expect("queued suffix archives");
    let body = q
        .store
        .header_txs
        .get_list(h2)
        .unwrap()
        .expect("queued body");
    assert_eq!(body.len(), 3, "the suffix is the three archived txs");
    let foreign_fk = body[0];
    let pay1_fk = body[1];
    let pay2_fk = body[2];
    assert!(
        foreign_fk.0 > newest.0,
        "the suffix starts above the durable tail"
    );
    q.confirm_block(Height(2), &header2.hash)
        .expect("suffix confirms");
    assert!(
        !q.store
            .scripthash
            .create_fks(&sh_a)
            .unwrap()
            .contains(&pay1_fk),
        "the suffix is still queued"
    );
    let view = q.pin_sh_chain_view().unwrap().expect("queued tip");
    let rows = |after: Option<[u8; 32]>, keeps: bool, limit: usize, order| {
        let filter = rbitcoin_query::HistoryFilter {
            after_txid: after,
            after_absent_keeps_older: keeps,
            limit: Some(limit),
            order,
            ..rbitcoin_query::HistoryFilter::open()
        };
        q.scripthash_history_summary_filtered_in(&sh_a, &filter, &view)
            .expect("history page")
    };
    let asc = rbitcoin_query::HistoryOrder::HeightAsc;
    let newest_first = rbitcoin_query::HistoryOrder::NewestFirst;

    let page = rows(None, false, 1, asc);
    assert!(!page.cursor_missing);
    assert_eq!(
        page.rows[0].tx_fk, oldest,
        "no cursor starts at the oldest row"
    );

    let page = rows(None, false, 1, newest_first);
    assert_eq!(
        page.rows[0].tx_fk, pay2_fk,
        "no cursor ends at the queued tip"
    );

    let page = rows(Some(pay1_txid), false, 1, asc);
    assert!(!page.cursor_missing, "the first queued row is on this key");
    assert_eq!(page.rows[0].tx_fk, pay2_fk, "the next queued row follows");

    let page = rows(Some(pay2_txid), false, 2, newest_first);
    assert!(!page.cursor_missing, "the queued tip is on this key");
    assert_eq!(
        page.rows.iter().map(|row| row.tx_fk).collect::<Vec<_>>(),
        vec![pay1_fk, newest],
        "newer-first from the queued tip is the prior queued row, then the durable tail"
    );

    let page = rows(Some(last_txid), false, 2, asc);
    assert!(!page.cursor_missing, "the durable tail is on this key");
    assert_eq!(
        page.rows.iter().map(|row| row.tx_fk).collect::<Vec<_>>(),
        vec![pay1_fk, pay2_fk],
        "forward from the durable tail continues into the queued suffix"
    );

    let page = rows(Some(second_txid), false, 1, newest_first);
    assert!(!page.cursor_missing);
    assert_eq!(
        page.rows[0].tx_fk, oldest,
        "newer-first from the second payer is the first payer"
    );

    let page = rows(Some(foreign_txid), false, 1, asc);
    assert!(page.cursor_missing, "the foreign tx pays another script");
    assert!(page.rows.is_empty(), "a missing cursor clears the page");

    let page = rows(Some(foreign_txid), true, 1, asc);
    assert!(page.cursor_missing);
    assert_eq!(
        page.rows[0].tx_fk, oldest,
        "the foreign cursor is newer than the durable list, so the oldest row stays"
    );

    let page = rows(Some(gap_txid), false, 1, asc);
    assert!(page.cursor_missing, "the gap tx is not on this key");
    assert!(page.rows.is_empty());

    let page = rows(Some(gap_txid), true, 1, asc);
    assert!(page.cursor_missing);
    assert_eq!(
        page.rows[0].tx_fk, oldest,
        "a gap cursor keeps the payer that landed before it"
    );
}

/// A torn history page is an index fault. Disconnect still moves the tip.
#[test]
fn history_page_read_fault_does_not_fail_disconnect() {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled("sh-history-torn-read");
    let _keep = dir;
    let built = connect_floor(&q);
    q.index_sh_spends().expect("promotion");
    assert!(q
        .store
        .scripthash
        .history_stats(&built.sh_a)
        .unwrap()
        .is_some());
    let root = q.store.path();
    let mut files = Vec::new();
    let body = root.join("scripthash.body");
    if body.is_dir() {
        for ent in std::fs::read_dir(&body).unwrap() {
            let path = ent.unwrap().path();
            if path.is_file() {
                files.push(path);
            }
        }
    } else if body.is_file() {
        files.push(body);
    }
    let ovf = root.join("scripthash.ovf").join("body");
    if ovf.is_file() {
        files.push(ovf);
    }
    assert!(!files.is_empty(), "scripthash body");
    for path in &files {
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(0)
            .unwrap();
    }
    q.disconnect_tip().expect("torn history read degrades");
    assert!(q.sh_degraded(), "the index read is a fault");
    let reason = q.sh_degraded_reason().unwrap_or_default();
    assert!(
        reason.contains("disconnect history read"),
        "reason was {reason}"
    );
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
