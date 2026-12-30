Fixed

- **`getrawtransaction` with a `blockhash` answers from one chain view.** A
  reorg during the call could count `confirmations` against the new branch
  while the reply still said the block was active. The block is checked again
  after the other reads, together with the tip (#3130).
