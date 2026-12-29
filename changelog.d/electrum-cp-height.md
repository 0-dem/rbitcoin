Added

- **Electrum checkpoint proofs.** `blockchain.block.header` and
  `blockchain.block.headers` with a non-zero `cp_height` return the merkle
  `branch` and `root` over block hashes `0..=cp_height`, as ElectrumX and
  electrs do, so a wallet can check headers against the checkpoint it ships
  with. `block.headers` proves the last header it returns. A `cp_height`
  below the height or above the tip is an error. After a restart the first
  proof with `cp_height` 1024 or more reads every block hash up to it once;
  later ones read about two runs of 1024 hashes.
