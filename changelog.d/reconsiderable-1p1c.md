Changed

- **Local `sendrawtransaction` no longer pairs a child with a fee-rejected peer
  parent.** Matching Bitcoin Core, `extra_compact` stays strictly for BIP152
  compact-block fill (never 1p1c lookup); callers submitting a local 1p1c pair
  should use `submitpackage`.
- **Peer 1p1c and orphan handling follow Core's reconsiderable-rejects model.**
  A peer-originated parent below the rolling floor (`mempool min fee`), static
  min relay feerate (`min relay fee`), or insufficient RBF fee (`RbfInsufficient`,
  see `pair-package-rbf.md`), including a 0-fee version-2 parent, is
  recorded in `recent_rejects_reconsiderable`. Re-announced `WTx` `inv`s (and
  `Tx` `inv`s when `txid == wtxid`) for that parent are suppressed while a
  child missing it parks in the orphanage and fetches missing parent(s) by txid
  from its peer (an orphan missing more than one reconsiderable non-segwit
  parent with `txid == wtxid`, or any parent txid in hard `recent_rejects`, is
  dropped and added to hard `recent_rejects` by txid and wtxid). Re-sending a
  reconsiderable parent with no waiting orphan skips UTXO revalidation until
  the next block (or, as an rbitcoin extension beyond Core, direct tx receipt
  after a positive `prioritisetransaction` delta on that tx); when a waiting
  orphan exists from that peer, it pairs with that peer's newest announced
  waiting child (skipping in-flight promotions, hard-rejected child txids, and
  any child that fails to spend the parent's dust) and evaluates combined
  modified fees — resolving live mempool prevouts and `prioritisetransaction`
  deltas — over combined sigop-adjusted vsizes (or admits a dust-free parent
  alone if it now clears the floor). Failed packages (other than parent
  failure, unresolved prevout, concurrent duplicate, durable store fault, or
  `mempool full`) record the package hash as reconsiderable; non-hard
  package/pool failures (fee, trim, cluster limit, RBF) leave the child parked
  for every announcer, while hard child-specific failures evict the
  child globally.
