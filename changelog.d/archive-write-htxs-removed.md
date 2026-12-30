Removed

- **`ibd: perf_full` no longer reports `arch_write_htxs_ms`, `arch_write_spend_ms`, or `arch_write_flush_ms`.** All three always read 0 on a running node: header ranges are stored in the Class C commit, spends stopped being written by the archive write in 0.7, and nothing ever wrote the flush timer.
