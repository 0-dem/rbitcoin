Fixed

- **`getrawtransaction` and REST `/tx` give a mined transaction its block
  during catch-up.** They named it as a mempool transaction (#2356).
- **`getblockchaininfo` describes one block.** A block that connected during
  the call could pair one height with the next block's hash (#2828).
- **`submitpackage` no longer says "mempool full" for a transaction it
  accepted** when another thread was using the pool (#2828).
