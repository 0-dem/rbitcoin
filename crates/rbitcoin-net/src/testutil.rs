//! Test-only `ChainHub` and loopback listener builders. Not an operator API.

use crate::chain::ChainHub;
use rbitcoin_consensus::{ChainParams, Milestone};
use rbitcoin_query::Query;
use std::net::{Ipv4Addr, SocketAddr};

/// Regtest [`ChainHub`] with no milestone over `query`.
pub fn regtest_hub(query: Query) -> ChainHub {
    ChainHub::new(query, ChainParams::regtest(), Milestone::NONE)
}

/// Tiny-head regtest [`ChainHub`] for tests. Not an operator API.
#[cfg(debug_assertions)]
pub fn tiny_regtest_hub_labeled(label: &str) -> (rbitcoin_query::testutil::TempDir, ChainHub) {
    let (dir, q) = rbitcoin_query::testutil::tiny_query_labeled(label);
    let hub = regtest_hub(q);
    (dir, hub)
}

/// Bind an ephemeral IPv4 loopback Tokio listener and return `(listener, local_addr)`.
pub async fn bind_loopback() -> (tokio::net::TcpListener, SocketAddr) {
    let listener = crate::listen::bind_tcp(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .expect("bind loopback listener");
    let addr = listener.local_addr().expect("loopback local_addr");
    (listener, addr)
}

/// Bind an ephemeral IPv4 loopback `std::net` listener and return `(listener, local_addr)`.
pub fn bind_std_loopback() -> (std::net::TcpListener, SocketAddr) {
    use socket2::{Domain, Socket, Type};
    let sock = Socket::new(Domain::IPV4, Type::STREAM, None).expect("loopback socket");
    #[cfg(not(windows))]
    sock.set_reuse_address(true).expect("loopback reuseaddr");
    sock.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())
        .expect("bind std loopback listener");
    sock.listen(128).expect("listen std loopback listener");
    let listener: std::net::TcpListener = sock.into();
    let addr = listener.local_addr().expect("std loopback local_addr");
    (listener, addr)
}

/// The settle generation a [`crate::JoinedRead`] would check now.
pub fn settle_gen(hub: &crate::MempoolHub) -> u64 {
    hub.pool_settle_gen()
}

/// The settle generation a [`crate::JoinedRead`] would sample, after its wait.
pub fn settle_sample(hub: &crate::MempoolHub) -> u64 {
    crate::tx_relay::pool_settle(Some(hub))
}

/// [`crate::JoinedRead::pool_script_txs`], also while the pool is held.
pub fn script_txs(
    hub: &crate::MempoolHub,
    scripthash: &[u8; 32],
) -> Vec<crate::ElectrumMempoolItem> {
    hub.scripthash_mempool(scripthash)
}

/// [`crate::JoinedRead::pool_script_fees`], also while the pool is held.
pub fn script_fees(hub: &crate::MempoolHub, scripthash: &[u8; 32]) -> Vec<([u8; 32], i64)> {
    hub.scripthash_mempool_fees(scripthash)
}

/// [`crate::JoinedRead::pool_indexes`], also while the pool is held.
pub fn script_indexes(
    hub: &crate::MempoolHub,
    scripthash: &[u8; 32],
    txid: &bitcoin::Txid,
) -> bool {
    hub.scripthash_indexes_tx(scripthash, txid)
}

/// [`crate::JoinedRead::pool_script_delta`], also while the pool is held.
pub fn script_delta(
    hub: &crate::MempoolHub,
    scripthash: &[u8; 32],
) -> Result<i64, rbitcoin_query::QueryError> {
    hub.scripthash_unconfirmed_delta(scripthash)
}
