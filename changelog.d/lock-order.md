Changed

- **The node's main locks have one checked order.** Three deadlocks came from
  two threads taking them in opposite orders, or from one thread taking a lock
  twice (#2784, #2911, #2941). A reorg can no longer be written without the
  connect lock, and a thread that takes a main lock out of order stops with a
  `lock order` panic that names both locks, instead of hanging the node when
  it loses a race (#3017).
- **Two more waits of that kind are gone.** `generateblock` with
  `submit=false` on a store without genesis, and a reorg whose mempool write
  failed after it displaced a transaction, could each hang the node.
