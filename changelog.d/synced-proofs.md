Changed

- **A store write that names bytes on disk now needs proof that they were
  synced.** A sync returns a value, and the length, commit or marker that
  depends on it takes that value, so leaving out the sync or reordering it no
  longer compiles. The syncs, their order and the file formats are unchanged.
