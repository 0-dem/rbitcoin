Fixed

- **Growing a store table no longer hits spurious `ENOSPC` on OpenZFS.**
  `TableFile::grow_to_at_least` called `fallocate(fd, 0, 0, target)` for the
  entire file length rather than the newly appended tail `[before, target)`.
  On OpenZFS, mode-0 `fallocate` checks the requested `len` directly against
  available space scaled by `zfs_fallocate_reserve_percent`, so growing a
  file larger than free space (such as `seqsigwit.body`) failed with `ENOSPC`
  even with hundreds of GiB free. It now calls
  `fallocate(fd, 0, before, target - before)`.
