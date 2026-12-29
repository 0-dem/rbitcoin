Fixed

- **Electrum `listunspent` and Esplora `/utxo` no longer show a confirmed
  output as unspent after it has been spent on-chain.** When the mempool is
  not stripped on connect (`--blocks-only` or during IBD), a pooled
  transaction already covered by the scripthash view could reappear at height
  0 once its output was spent on-chain. Covered entries are now skipped when
  overlaying mempool UTXOs, and mempool stats count a transaction only when
  its body is still present (#3099).
