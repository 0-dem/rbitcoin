Fixed

- **Rate limiting for repeated peer/client log lines (`RepeatedInfo`) is now
  process-wide** instead of per-thread, and now covers P2P inbound rejections
  and malformed/unknown SV2 session frames.
- **Logger output escapes C1 control characters (`U+0080..=U+009F`)** in
  addition to ASCII C0/DEL.
- **Removed remaining `eprintln!` bypasses in `rbitcoin-store` and
  `rbitcoin-query`,** routed `FutureTip` through `rbitcoin_log::error!` once
  instead of printing twice, deferred the `--tor-control-password` warning
  until after logger initialization, and raised mempool dump/import failures
  and unpunished-peer notices to `WARN`.
