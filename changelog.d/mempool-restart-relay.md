Fixed

- **A block that connects while the saved mempool is rechecked at startup no
  longer drops its transactions' unconfirmed children.**
- **A transaction loaded from the saved mempool is announced when its private
  broadcast ends.** It was skipped after a restart.
- **`submitpackage` counts `prioritisetransaction` deltas** toward the package
  feerate, as Core does.
