Added

- **`submitpackage` and Esplora `POST /txs/package` support Core's package RBF.**
  They replace a pool conflict with one parent and its child, judged together.
  A commitment and its fee-bumping child can now replace the other side's
  commitment, which the parent alone does not pay to replace (#2920).
