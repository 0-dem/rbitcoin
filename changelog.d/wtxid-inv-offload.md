Fixed

- **Contended `inv` classification no longer stalls the node.** When the
  transaction state used to classify an `inv` is busy — cached transaction
  data, recent reject and reconsiderable lists, recent confirmed set,
  local-origin tracking, or the mempool sync backlog — classification
  resumes on the blocking pool instead of stalling the async worker or
  falling back to fetching the transaction.
