fn lookups(st: &App, mp: &Hub, id: &Txid) {
    let _ = mp.get_tx(id);
    let _ = st.mempool.as_ref().is_some_and(|m| m.contains(id));
    let _ = MempoolHub::get_tx(mp, id);
}
