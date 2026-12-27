fn lookups(read: &JoinedRead<'_>, seen: &HashSet<Txid>, id: &Txid) -> bool {
    read.pool_tx(id).is_some() || read.pool_holds(id) || seen.contains(id)
}
