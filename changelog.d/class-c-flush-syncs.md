Changed

- **Flushing dirty Class C tables syncs each file once, not twice.** The
  flush synced every dirty table through `flush`, which also rewrote its
  header length, then synced it again before clearing the page guard mark.
  It now syncs all dirty tables in one overlapped barrier after their pages
  and lengths are written, then clears the mark. The order of the steps a
  crash depends on is unchanged. This matters most on macOS, where each
  sync is an `F_FULLFSYNC` (#2889).
