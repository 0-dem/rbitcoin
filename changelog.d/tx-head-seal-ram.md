Changed

- **`tx.head` segment sealing and BDZ builds use less transient memory.** The
  value-assigned BDZ MPHF is written before the binary fuse8 filter, so the
  value and multi-level tables are freed before the fuse8 peel runs. The v2
  header and fingerprint slice are written directly without copying the body
  into a second buffer. Peel scratch is freed before the fingerprint array is
  allocated, key and value arrays are pre-sized from the unique key count,
  scratch reservations for `q` and `order` are exact, and BDZ seen and assigned
  flags use packed bitsets, with compact assignment reusing the occupancy
  bitset.
