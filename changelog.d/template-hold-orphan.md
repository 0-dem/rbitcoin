Fixed

- **A block connect no longer deadlocks with a template request when an orphan is
  parked.** Template sampling now waits asynchronously when a connect, disconnect
  or reorg owns the stripped tip instead of blocking `rbtc-off-pool`. Orphans of
  confirmed block transactions are claimed in one mempool write and promoted
  after the template hold drops, removing one off-pool round trip per block
  transaction.
