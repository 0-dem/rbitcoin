Fixed

- **A node no longer truncates another node's `--datadir-cold`.** Starting
  with the wrong cold directory cut its files to the starting node's own
  transaction count, and the owner then had to resync. The cold store now
  records which datadir it belongs to (`cold.owner`), and a mismatch or an
  empty mount point is refused before any file changes. An existing cold
  store is recorded on its first start when its transaction count matches the
  datadir (or when an unpruned witness locator matches the hot count after an
  interrupted append). If 0.11 refuses the cold store after an unclean
  `v0.10.x` stop, verify `--datadir-cold` is the right directory before
  restarting the previous release to stop it cleanly (see
  `docs/operator/operations.md`). A running node also locks the cold
  directory, so two nodes cannot share one. #2870.
