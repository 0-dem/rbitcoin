Fixed

- **Passing `--net-permission-bind` before `--listen` (or in the conf file with a CLI `--listen`) no longer drops its P2P listener.** Earlier CLI and conf bind grants are re-attached after the first CLI `--listen` resets conf listeners, while an explicit `--listen=0` or `--no-listen` still drops them and `--no-listen=0` does not reset listeners. Non-`v1` grants left without a listener now fail config validation just like `v1` grants.
- **`--startup-notify` no longer blocks `/readyz` or RPC `stop`.** The node now enters the following phase before launching the command in the background, matching Bitcoin Core.
- **`/readyz` now returns 503 (`scripthash index degraded`) when `--sh-index` is degraded.** Previously it checked only block lag, so probes stayed 200 while address queries answered 503.
- **`--min-relay-tx-fee` and `--block-min-tx-fee` reject junk past eight decimals, non-digits, overflow, and values above 21,000,000 BTC.** Previously, the parser truncated everything past eight fractional characters unread and saturated on overflow.
