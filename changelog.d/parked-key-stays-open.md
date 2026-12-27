Fixed

- **An inbound v2 peer whose key starts with the network magic is held open, as
  in Core.** We closed our sending side as soon as we had answered it, so a peer
  that hangs up on that lost its connection at once. It now stays until it
  closes, sends too much, or the handshake times out.
