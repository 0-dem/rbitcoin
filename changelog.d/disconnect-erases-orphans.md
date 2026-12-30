Fixed

- **A disconnecting peer's orphans are always erased.** If the mempool is busy when a session ends, the node now hands the erase to `rbtc-off-pool` instead of skipping it, so that peer's orphan transactions no longer stay parked until they expire.
