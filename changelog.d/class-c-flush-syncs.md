Changed

- **Flushing dirty Class C tables syncs each file once, not twice.** Before, each dirty table was flushed, its header length rewritten, and then synced again before the page guard mark was cleared. Now all dirty tables are synced in one overlapped barrier after their pages and lengths are written, then the mark is cleared. The order of steps a crash depends on is unchanged. This matters most on macOS, where each sync is an `F_FULLFSYNC` (#2889).
