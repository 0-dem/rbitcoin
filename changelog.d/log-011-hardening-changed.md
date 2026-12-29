Changed

- **Logging macros and `--api-log` skip argument formatting and locking when
  disabled.** Disabled `info!`/`warn!`/`error!`/`debug!`/`trace!` calls no
  longer evaluate their arguments (via `bool::then` so clippy cognitive
  complexity stays unchanged). RPC, Esplora, and Electrum check
  `rbitcoin_log::api_log_active()` before serializing parameters or locking
  the API log file, and Electrum bounds parameter serialization for the log.
- **`logging '["api"]'` now works at any log level.** `--log-level debug`
  leaves the `api` category off (while `--log-level trace` enables all 13),
  and enabling `api` at runtime emits `api:` lines without requiring
  `--log-level trace`.
- **Added `--log-categories LIST` / `log_categories=LIST`** so operators can
  enable or disable specific debug categories at startup (comma-separated
  names, `all`, or `none`).
- **API log lines record the TCP peer address or `unix` for RPC and Esplora,**
  cap and redact `method` and `err` (covering long Esplora query strings), and
  log `blockchain.silentpayments.subscribe` errors with measured `wall_ms`.
