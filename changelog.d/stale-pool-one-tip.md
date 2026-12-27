Changed

- **Mempool RPCs refuse a pool that catch-up has not stripped yet.** After a
  restart that has to catch up, the saved mempool can hold transactions that
  are already mined. `getmempoolentry`, `getmempoolinfo`,
  `getmempoolancestors`, `getmempooldescendants`, `getmempoolcluster`,
  `getmempoolfeeratediagram` and `gettxspendingprevout` now return `-10` while
  such a pool is not empty, as `getrawmempool` already did (#2356).
