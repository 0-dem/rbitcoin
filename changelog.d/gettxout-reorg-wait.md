Fixed

- **`gettxout` waits for a slow reorg to finish.** It and REST `getutxos`
  failed with `chain view moved` after 5 seconds, and at once for later calls,
  and LND shut down on that error. They now wait up to 10 minutes. (#2946)
