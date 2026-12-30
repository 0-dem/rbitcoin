Fixed

- **RBF conflict evaluation uses `prioritisetransaction` modified fees.** Prepare, dry-run evaluation, and commit each evaluate both the incoming transaction and conflict sums against one priority snapshot for BIP 125 RBF, Libre RBFR, and TRUC sibling eviction. Modified fees are clamped to `0..=u64::MAX`, and caller-supplied fixed deltas such as `0` on reorg re-admission are preserved (#2496).
