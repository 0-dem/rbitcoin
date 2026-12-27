Fixed

- **`prioritisetransaction` can no longer hang the node.** It could wait
  forever on a transaction that was being accepted, and that transaction on it.
  So could a block that mined a prioritised transaction.
