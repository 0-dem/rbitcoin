//! Shared Electrum / Esplora scripthash UTXO + mempool overlay.

use bitcoin::hashes::Hash;
use bitcoin::OutPoint;
use rbitcoin_net::JoinedRead;
use rbitcoin_primitives::Fk;
use rbitcoin_query::{QueryError, ScriptHashUtxo, ShJoinSlot};
use rbitcoin_store::script_hash;
use std::collections::HashMap;
use std::sync::Arc;

/// The script's coins as `read` sees them: the confirmed ones at its view,
/// plus mempool funding, minus mempool spends (Electrum rules). At a named
/// block, the confirmed ones alone.
pub fn scripthash_utxos(
    read: &JoinedRead<'_>,
    sh: &[u8; 32],
    slot: &mut Option<Arc<ShJoinSlot>>,
    cap_live: bool,
) -> Result<Vec<ScriptHashUtxo>, QueryError> {
    let query = read.query();
    let mut out = match read.view() {
        Some(view) if read.is_at_block() => {
            return query.scripthash_confirmed_utxos(sh, slot, &view, cap_live);
        }
        Some(view) => query.scripthash_confirmed_utxos(sh, slot, &view, cap_live)?,
        None => {
            let Some(view) = query.pin_sh_chain_view()? else {
                *slot = None;
                return Ok(Vec::new());
            };
            query.scripthash_confirmed_utxos(sh, slot, &view, cap_live)?
        }
    };
    overlay_mempool_utxos(&mut out, read, sh);
    Ok(out)
}

fn overlay_mempool_utxos(out: &mut Vec<ScriptHashUtxo>, read: &JoinedRead<'_>, sh: &[u8; 32]) {
    out.retain(|x| {
        let op = OutPoint {
            txid: bitcoin::Txid::from_byte_array(x.tx_hash),
            vout: x.tx_pos,
        };
        read.pool_spender(&op).is_none()
    });
    for item in read.pool_script_txs(sh) {
        if out.iter().any(|u| u.tx_hash == item.txid) {
            continue;
        }
        let tid = bitcoin::Txid::from_byte_array(item.txid);
        let Some(tx) = read.pool_tx(&tid) else {
            continue;
        };
        for (vout, o) in tx.output.iter().enumerate() {
            if !pays_coin_to(o, sh) {
                continue;
            }
            let op = OutPoint {
                txid: tid,
                vout: vout as u32,
            };
            if read.pool_spender(&op).is_some() {
                continue;
            }
            out.push(ScriptHashUtxo {
                tx_hash: item.txid,
                tx_pos: vout as u32,
                height: item.height,
                value: o.value.to_sat() as i64,
                create_tx_fk: Fk::NULL,
            });
        }
    }
}

/// `o` pays `sh` and is a coin (not Core `CScript::IsUnspendable`).
fn pays_coin_to(o: &bitcoin::TxOut, sh: &[u8; 32]) -> bool {
    let script = o.script_pubkey.as_bytes();
    script_hash(script) == *sh && !rbitcoin_consensus::policy::is_unspendable(script)
}

/// Esplora `mempool_stats` for a scripthash, counted as electrs counts its
/// mempool history: every coin a pooled tx pays the script is funded, and
/// every pooled input that spends a coin of the script is spent, whether that
/// coin is confirmed or itself in the pool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MempoolShStats {
    pub tx_count: u32,
    pub funded_txo_count: u32,
    pub funded_txo_sum: i64,
    pub spent_txo_count: u32,
    pub spent_txo_sum: i64,
}

/// A pooled tx is indexed under the scripts of its outputs and of the coins
/// it spends, so a script with no pooled tx has no pooled spend either: the
/// stats are zero and no confirmed coin is read. A confirmed coin a pooled
/// tx spends is one Class A output read, not a listunspent walk. `slot` is
/// unused; the chain-stats caller may still pass the join it filled.
pub fn scripthash_mempool_stats_slot(
    read: &JoinedRead<'_>,
    sh: &[u8; 32],
    slot: &mut Option<Arc<ShJoinSlot>>,
) -> Result<MempoolShStats, QueryError> {
    let _ = slot;
    let query = read.query();
    let items = read.pool_script_txs(sh);
    let mut stats = MempoolShStats::default();
    if items.is_empty() {
        return Ok(stats);
    }
    let visible = query.sh_visible_through_height();
    // Pooled txs of `sh` the view does not cover. A coin one of them pays is
    // counted here. A pooled input that spends a confirmed coin of `sh` is
    // one Class A read. Each body is dropped once its coins of `sh` and its
    // input outpoints are taken.
    let mut coins = HashMap::new();
    let mut inputs = Vec::new();
    for item in items {
        if query.sh_visible_confirm(&item.txid, visible)?
            == rbitcoin_query::ShVisibleConfirm::Covered
        {
            continue;
        }
        stats.tx_count = stats.tx_count.saturating_add(1);
        let txid = bitcoin::Txid::from_byte_array(item.txid);
        let Some(tx) = read.pool_tx(&txid) else {
            continue;
        };
        for (vout, o) in tx.output.iter().enumerate() {
            if !pays_coin_to(o, sh) {
                continue;
            }
            let value = o.value.to_sat() as i64;
            stats.funded_txo_count = stats.funded_txo_count.saturating_add(1);
            stats.funded_txo_sum = stats.funded_txo_sum.saturating_add(value);
            let vout = vout as u32;
            coins.insert(OutPoint { txid, vout }, value);
        }
        inputs.extend(tx.input.iter().map(|input| input.previous_output));
    }
    for prev in &inputs {
        let value = if let Some(&value) = coins.get(prev) {
            Some(value)
        } else {
            confirmed_prevout_value(query, sh, prev)?
        };
        let Some(value) = value else {
            continue;
        };
        stats.spent_txo_count = stats.spent_txo_count.saturating_add(1);
        stats.spent_txo_sum = stats.spent_txo_sum.saturating_add(value);
    }
    Ok(stats)
}

/// Value of a confirmed prevout that pays `sh`. `None` when the outpoint is
/// not on the best chain or pays something else. One Class A output read.
fn confirmed_prevout_value(
    query: &rbitcoin_query::Query,
    sh: &[u8; 32],
    op: &OutPoint,
) -> Result<Option<i64>, QueryError> {
    let Some((_fk, _height, outs)) =
        query.connected_tx_outputs_at(&op.txid.to_byte_array(), &[op.vout])?
    else {
        return Ok(None);
    };
    let Some((_, out)) = outs.into_iter().find(|(vout, _)| *vout == op.vout) else {
        return Ok(None);
    };
    if script_hash(&out.script) != *sh || rbitcoin_consensus::policy::is_unspendable(&out.script) {
        return Ok(None);
    }
    Ok(Some(i64::try_from(out.value).unwrap_or(i64::MAX)))
}
