Fixed

- **Electrum `blockchain.transaction.broadcast_package` with `verbose`
  answers Core's `submitpackage` object.** `tx-results` was keyed by txid and
  held only `allowed`, and a refused package was a JSON-RPC error. Rows are
  now keyed by wtxid with `vsize` and `fees`, and a refusal is a result that
  gives `package_msg` and the reason for each member (#2360).
