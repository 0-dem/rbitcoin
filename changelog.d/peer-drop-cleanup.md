Fixed

- **Dropped peers no longer hold up initial sync.** A slot removed after a stall, a slow-peer kick, or an aborted task now also releases its header requests and address budget.
- **A refused header rewind clears stale state.** A header rewind whose new path is refused after the old blocks were disconnected now clears the state above the fork point.
- **Competing testnet header checks use the right difficulty and clock.** Header checks on a competing testnet chain read that chain's own difficulty, not the stored chain's, and use the node clock.
- **A slow `--connect` peer is not disconnected for its download rate.**
- **A block no connected peer has no longer holds up later requests.** A retired request is not sent again to a peer that cannot serve it.
