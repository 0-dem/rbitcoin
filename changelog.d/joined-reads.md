Fixed

- **Address history no longer leaves out a transaction during a reorg.**
  Esplora `/address/:a/txs`, `/scripthash/:h/txs`, their `/txs/mempool` pages
  and the multi-address `txs` routes, Electrum `get_mempool`, and RPC
  `getrawtransaction` and `gettxspendingprevout` could answer while a
  disconnected transaction was in neither the chain nor the mempool. They now
  wait for the pool like the coin reads do, and answer 503 or
  `chain view moved` if it stays held. Outspends, transaction and coin reads
  that a new block interrupts are read again instead of failing (#3016).
