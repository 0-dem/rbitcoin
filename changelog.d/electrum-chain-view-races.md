Fixed

- **Electrum `blockchain.transaction.get` serves only current transactions.** It no longer serves a transaction of a disconnected block that is not back in the mempool, and serves the mempool's copy when it is.
- **Electrum verbose `blockchain.transaction.get` with `asof:` counts `confirmations` to that block.** It no longer counts to the live tip.
- **Electrum `blockchain.scripthash.subscribe` waits for a connect or reorg to settle.** It now waits as `get_history` does, so it cannot store and answer a status that missed a payment.
- **Electrum requests waiting for a store-read slot give up their place when the client disconnects.** They no longer hold a place after the client is gone.
- **Electrum `blockchain.silentpayments.unsubscribe` takes a store-read slot.** A timestamp start reads headers, so it now takes a slot.
