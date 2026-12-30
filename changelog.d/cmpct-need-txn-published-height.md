Fixed

- **Avoid blocking disk I/O and height-index rebuilds on the Tokio reactor
  when requesting missing compact-block transactions.** `on_cmpct_need_txn` now
  uses the lock-free `published_height_of_hash` snapshot instead of
  `height_of_hash` (#3094).
