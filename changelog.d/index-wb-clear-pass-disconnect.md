Fixed

- **A chain disconnect during a side-index build no longer panics or logs a
  wrapped height count.** `index_writebehind::io_loop` now clears the active
  build pass on disconnect and computes the completed height count with
  saturating arithmetic (#3098).
