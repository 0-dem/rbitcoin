Fixed

- **`prioritisetransaction` can no longer hang the node.** When it ran while a
  transaction was being accepted, or while a block mined a prioritised one,
  the two could wait for each other forever.
