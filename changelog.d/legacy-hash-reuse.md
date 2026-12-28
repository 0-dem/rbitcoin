Changed

- **A block check reuses a legacy signature hash within a script.** Every
  signature check hashed the whole transaction again, so a 2-of-3 multisig
  input hashed it up to three times. The last eight hashes of a script are now
  kept until it ends, as mempool checks already did. Script results are
  unchanged.
