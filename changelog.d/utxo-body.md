Changed

- **Esplora `/utxo` encodes its body directly from the listing.** Rows serialize
  one at a time, without building a JSON tree of the whole answer, so a large
  answer holds its output buffer rather than a tree several times its size. An
  answer under 4 KiB encodes on the handler's thread; a larger one encodes on
  `rbtc-scripts-*`. The body bytes are unchanged.
