Changed

- **BIP-352 tweak backfill no longer copies every transaction's outputs.**
  `load_tweak_wave` kept a clone of each wave transaction's output list only
  to check whether an input spends a transaction in the same wave. It now
  keeps a set of those transactions instead (#2889).
