Changed

- **Esplora transaction JSON reads each parent once for its prevouts.** A
  transaction with several inputs from one parent read that parent's body once
  per input; the prevouts are now grouped by parent and each parent body is
  read once, whether looked up by stored create key or by txid. The JSON is
  unchanged.
