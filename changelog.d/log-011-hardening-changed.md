Changed

- **Disabled logging calls and `--api-log` no longer format arguments or take the API log lock.** Disabled `info!`/`warn!`/`error!`/`debug!`/`trace!` calls no longer evaluate their arguments. RPC, Esplora, and Electrum check whether API logging is active before serializing parameters or locking the API log file, and Electrum bounds parameter serialization for the log.
- **`logging '["api"]'` now works at any log level.** `--log-level debug` leaves the `api` category off (while `--log-level trace` enables all 13), and enabling `api` at runtime emits `api:` lines without requiring `--log-level trace`.
- **Added `--log-categories LIST` / `log_categories=LIST`** so operators can enable or disable specific debug categories at startup (comma-separated names, `all`, or `none`).
- **API log lines record the TCP peer address or `unix` for RPC and Esplora,** cap and redact `method` and `err` (covering long Esplora query strings), and log `blockchain.silentpayments.subscribe` errors with measured `wall_ms`.
