Added

- **Peer 1p1c pairs support Core's package RBF.** A peer's parent that does not
  pay alone for the conflict it replaces is reconsidered with its child, and
  the pair replaces together. A commitment and its fee-bumping child now relay through this node
  when the other side's commitment is already in its mempool (#2920).
