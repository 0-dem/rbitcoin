Fixed

- **Block-hash height lookups stay accurate across same-height tip replacements.** A lookup reading headers while the tip was replaced at the same height could keep naming the disconnected block, and miss its replacement, until the next restart.
- **Compact block filter and silent-payment index builders follow same-height tip replacements.** They no longer stop short of a block that replaced the tip at the same height.
- **Scripthash rows for disconnected blocks are dropped.** Rows of a block that left the chain while its index job was running no longer stay in memory and in that script's pending list.
- **`getblockfilter` and `cfilters` rebuild damaged or stale filters on nodes that prune witnesses.** `getblockfilter` rebuilds the filter of a damaged row or a stale block on a node that prunes witnesses, and `cfilters` rebuilds that of a damaged row; in both, a reorg during the repair is no longer reported as a corrupt index.
