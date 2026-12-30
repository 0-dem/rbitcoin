Changed

- **The pages a person reads first are split into short sentences.**
  README, the security policy, architecture, compatibility, fee estimation,
  and the operator guides for setup, operations, storage, and client
  interfaces keep the same flags, numbers, and limits. The long
  Electrum and Esplora notes in `COMPAT.md` are subsections, including
  Electrum `testmempoolaccept`. `COMPAT.md` and `docs/mempool-fee-estimation.md` were clarified to match
  current behavior (no API or behavior changes): `GET /block-height/:height/tx/:index`
  returns the transaction, `POST /block-heights/txs/outs` returns one array
  element per requested position, each internal history body is one array of
  `{tx_hash, height}` objects, Esplora as-of responses stamp the requested
  hash (and omit chain-tip headers on an empty chain), and a fee target whose
  history is still loading has no historical rate while flow can still answer
  at α = 1. Schema, crash
  recovery, and the agent contracts are unchanged.
