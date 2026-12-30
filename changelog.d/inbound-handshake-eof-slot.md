Fixed

- **Closed inbound connections during magic-prefixed v2 handshakes release their slot promptly.** When an inbound peer sends the network magic followed by non-v1 bytes and then closes or half-closes the socket, the node no longer waits out the 60 s handshake timeout before freeing the inbound slot (#2969).
