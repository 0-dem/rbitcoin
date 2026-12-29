Changed

- **`/txs/chain` refuses a non-empty `?after_txid=` with a 400.** Its cursor is
  in the path (`/txs/chain/:last_seen_txid`). The parameter was ignored, so
  every page of a walk that sent it was the first one. An empty value stays
  omitted.
