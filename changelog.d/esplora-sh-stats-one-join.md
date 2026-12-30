Changed

- **`/address/:a` and `/scripthash/:h` compute confirmed and mempool stats from one database read.** The mempool stats reuse the confirmed stats' read at the same chain view, and are zero without a read when the script has no pooled tx. The totals are unchanged (#2889).
