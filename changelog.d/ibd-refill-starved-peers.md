Changed

- **IBD refills a drained peer within 5 ms.** The node used to assign block requests every 50 ms, so a peer serving small blocks finished its request well inside that and then sat idle. While a peer that takes block requests has nothing in flight and fewer than one window of blocks queued, the node now assigns requests every 5 ms.
- **An assign pass no longer sends one `getdata` per block.** The peer writer merges the `getdata` commands already queued behind the one it is sending. Sending one message per block is what an rbitcoin peer's rate limit answered with a disconnect.
