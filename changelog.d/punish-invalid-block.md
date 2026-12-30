Fixed

- **An invalid full block disconnects its sender.** A peer that sends an invalid block as a full `block` message is disconnected, as in Bitcoin Core. It used to keep its session. A peer that sent the block as a compact block is still kept (BIP 152). (#2967)
- **`getdata` for a block still being validated waits for the result.** The node used to send the full block at once, so its peers could receive an invalid block from it and disconnect it. A stale block is sent only if it was on the best chain since the last start. (#2967)
