Fixed

- **Growing a store table no longer hits spurious `ENOSPC` on OpenZFS.**
  The store now reserves only the newly appended tail `[before, target)` instead
  of the whole file length. On OpenZFS, mode-0 `fallocate` checks the requested
  `len` directly against available space scaled by `zfs_fallocate_reserve_percent`,
  so growing a file larger than free space (such as `seqsigwit.body`) failed with
  `ENOSPC` even with hundreds of GiB free. It now calls
  `fallocate(fd, 0, before, target - before)`.
