Changed

- **`/address/:a` and `/scripthash/:h` join the script's confirmed coins
  once.** The chain stats and the mempool stats each ran a full join, the
  second even when no pooled tx touched the script. The mempool stats now
  reuse the chain stats' join at the same pinned view, and are zero without
  a join when the script has no pooled tx. The totals are unchanged (#2889).
