Fixed

- **Esplora `/block/:hash/status` answers for a reorged-out block after a restart.** It returns `in_best_chain: false` instead of 404, so LDK's Esplora sync no longer fails on every attempt (#2914).
