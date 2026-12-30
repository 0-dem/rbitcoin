Fixed

- **Check `maxfeerate` after mempool membership and validation, using
  sigop-adjusted weight.** Re-broadcasting an already-pooled high-fee
  transaction now succeeds over RPC `sendrawtransaction`, Electrum/Esplora
  broadcast, and Electrum `blockchain.transaction.broadcast_package`; invalid
  single-tx high-fee broadcasts report their real validation or policy
  rejection reason instead of `-25 Fee exceeds maximum`; and high-sigop
  transactions whose sigop-adjusted feerate is within `maxfeerate` are
  accepted (#3042).
