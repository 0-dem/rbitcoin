Fixed

- **`gettxout` and REST `getutxos` with `checkmempool` no longer list unspendable mempool outputs as coins.** This covers `OP_RETURN` outputs and scripts over 10,000 bytes. Core does not list them either.
- **An SV2 session retries template building after a fee-check failure.** If its template could not be built during a fee check, it no longer ignores new `CoinbaseOutputConstraints` until the next block. It tries again on the template interval.
- **SV2 `RequestTransactionData` for template 0 answers `template-id-not-found`.** Template 0 is never sent, so the answer is no longer `stale-template-id`.
- **Large JSON-RPC requests, replies, and raw transactions are parsed, encoded, and decoded without running that work on the network threads.**
