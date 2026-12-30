Changed

- **A stop during catch-up leaves spend-store cleanup to the next run.** The
  stop waits for the running spend checkpoint and one more, and both also
  folded old segments into `spent.body`. They now stop folding once the node
  waits for them. The next start has no more blocks to replay than before
  (#2118).
