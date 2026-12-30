Fixed

- **Inbound peers on native Tor or `=onion` listeners report as `onion`.**
  They count as `onion` in `getpeerinfo` and `rbitcoin_peers{network}`,
  including before VERSION. `addr` and `addrbind` identify the TCP source
  and listening endpoint.
