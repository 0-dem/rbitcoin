Fixed

- **`--rpc-socket` and a unix `--esplora-listen` replace only a stale
  socket.** A start deleted whatever was at that path, an ordinary file or the
  socket of a node that was still running. Both are now an error that leaves
  the file in place. An empty `.lock` file beside the socket keeps two nodes
  that start together from doing the same to each other.
