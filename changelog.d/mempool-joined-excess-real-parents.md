Fixed

- **Post-reorg cluster trimming no longer drops unrelated high-feerate
  subtrees.** `TxGraph::joined_excess` now uses real mempool parent edges
  instead of synthetic linearization-order edges for readiness and cluster
  merges, so splitting a joined cluster drops only the excess chain or merge
  transaction (#3097).
