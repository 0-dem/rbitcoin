Fixed
- **`--peer-mempool-sync` also gets the mempool of a peer that is still
  loading it.** A Core that has just started lists only what it has loaded
  from `mempool.dat` so far and does not announce the rest, so those
  transactions stayed missing here. The node now asks again 1, 3, 7, 15 and
  31 minutes after the first request.
