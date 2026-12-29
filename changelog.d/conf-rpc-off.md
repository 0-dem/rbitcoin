Fixed

- **`rpc=0` in the conf file turns RPC off.** With `rpc_listen=` in the same
  file, RPC stayed on and nothing said so. `rpc=0` now also turns off
  `rpc_listen=` and `rpc_socket=`, above it or below it. A flag on the command
  line still overrides the file. A file that also sets `rest=1` or
  `rpc_cookie_file=` is refused, because those need RPC.
