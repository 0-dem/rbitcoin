Removed

- **`ibd: perf_full` drops `arch_write_htxs_ms`, `arch_write_spend_ms`,
  and `arch_write_flush_ms`.** All three always read 0 on a running node.
  The confirm path stores header ranges in the Class C commit, not the
  archive write. The archive write stopped putting spends in 0.7, and
  nothing ever wrote the flush timer.
