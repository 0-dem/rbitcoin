Fixed

- **Queued off-pool cleanup catches unwinds** so a poisoned lock cannot
  terminate the shared `rbtc-off-pool` thread.
- **A transaction that comes back does not inherit the isolated broadcast
  turn of an earlier admit.** A second local commit starts a fresh turn, any
  relay commit (with or without an announcer peer) drops the local-origin
  entry, `note_returned` marks any non-`Taken` open turn `IsolatedTurn::Ending`
  so `end_local_origin` never drops a fresh replacement turn, and the isolated
  broadcast loop checks that its taken turn is still open between peers.
- **Unbroadcast persistence no longer runs under `unbroadcast` or mempool
  locks, and replacing a witness clears its stale relay rows.**
  `unindex_txid` returns whether the sidecar file needs rewriting via
  `persist_unbroadcast` (serialized by `unbroadcast_file`, never taken under
  `inner`), and `insert_relay_maps` clears the prior witness's `relay_seq`,
  `accept_gen`, and (after releasing `relay_index`) `inv_sizes` entries.
