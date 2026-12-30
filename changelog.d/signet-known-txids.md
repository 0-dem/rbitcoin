Changed

- **Signet block signature checks no longer hash transactions twice.** Building the signed merkle root reuses the txids already computed during block confirmation instead of hashing every transaction after the coinbase again. Signet only.
