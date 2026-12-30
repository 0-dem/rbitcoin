Fixed

- **Bulk `/addresses/txs` and `/scripthashes/txs` endpoints now sort each
  script's mempool rows by display-hex descending before truncating.** Scripts
  with more than 50 mempool transactions no longer drop top-of-order entries or
  lose `?after_txid=` cursors during pagination (#3092).
