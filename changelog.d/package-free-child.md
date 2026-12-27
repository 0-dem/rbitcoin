Fixed

- **A package parent that pays for itself no longer carries a 0-fee child.**
  The package feerate counted every member, so a parent's fee lifted the child
  over the min relay fee in Electrum `broadcast_package`, and in
  `submitpackage` for a chain of three or more. A fee now pays only for its own
  transaction and that transaction's ancestors. The package is refused with
  `min relay fee not met` (#2494).
