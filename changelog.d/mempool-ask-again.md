Fixed
- **`--peer-mempool-sync` also gets the mempool of a peer that is still
  loading it.** A Core that has just started lists only what it has loaded
  from `mempool.dat` so far and does not announce the rest, so those
  transactions stayed missing here. The node now asks five times more, 1, 2,
  4, 8 and 16 minutes after the request before, or once the reply to that is
  worked off.
