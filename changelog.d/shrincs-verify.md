Added

- **SHRINCS signature verification.** `rbitcoin_consensus::shrincs::verify`
  checks a stateful (FXMSS + WOTS+C) or stateless (SLH-DSA, 2^40 budget)
  SHRINCS signature against a 48-byte public key, following BIP 363
  (`bitcoin/bips#2407` at `19e39029`, commit `c2072dd`; stateful leaf index
  up to four bytes). Scripts reach it only where the
  hashstone drafts are on, through a 48-byte key in leaf version 0xc2.
