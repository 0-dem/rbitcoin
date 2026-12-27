Changed

- **Each headers message is hashed once, before the IBD coordinator lock.**
  A batch of up to 2,000 headers was hashed again by almost every check
  while the header thread held the lock the block path also needs: the
  announcement note, the peer's chain record, two back-to-back
  proof-of-work scans, the link check, the short-reply work floor, the
  invalid-block and reopen checks, the checkpoint-witness reply, and, when
  the walk absorbs it, the context rules and the tip extension. The header
  thread now hashes and proof-checks the batch once before it takes the
  lock, and those checks read the result. What a batch is judged to be is
  unchanged (#2889).
