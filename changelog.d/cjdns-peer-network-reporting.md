Fixed

- **CJDNS peers are reported as `cjdns` when `--cjdns-reachable` is set.** With `--cjdns-reachable`, `getpeerinfo` and `rbitcoin_peers{network}` count connected CJDNS peers as `cjdns` even when `--only-net` excludes CJDNS. Outbound selection and `getnetworkinfo` reachability still follow `--only-net`.
