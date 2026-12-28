Changed

- **`rbitcoin-cli` uses TCP only with `--rpc-url`.** Without a socket in the
  datadir it sent the datadir's RPC token to `127.0.0.1` on the network's RPC
  port, whichever program was listening there. It now says which socket is
  missing, and `--rpcwait` waits for it. On Windows, where a node has no unix
  socket, the default stays `127.0.0.1`.
