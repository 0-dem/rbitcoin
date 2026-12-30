Fixed

- **`invalidateblock` no longer deadlocks with a block that connects at the same time.** It also marks that block when it is above the invalid one (#2887).
- **The heavier branch wins by total work.** When two waiting branches are both heavier than the chain, the one with the most total work connects, not the one with the most work since its fork (#2887).
- **Fee estimates forget disconnected blocks.** They now forget blocks disconnected by a reorg or `invalidateblock` (#2887).
- **Electrum unconfirmed balances account for a just-confirmed spend.** The unconfirmed balance takes off the spend of an output that has just confirmed while the mempool still holds its transaction (#2887).
- **`submitpackage` reports `other-wtxid` for a witness change.** It reports `other-wtxid` when the same transaction enters the mempool with another witness while the package is being checked (#2887).
- **Relative time locks are refused when the coin's median time cannot be read.** Such a transaction is refused instead of treating the lock as over (#2887).
