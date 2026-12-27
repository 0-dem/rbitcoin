Changed

- **The nightly mutation run also tests the store's `pread` backend.** It ran
  only on io_uring, so it reported misses in code that the `pread-release`
  job covers. A store miss now gets the store's tests once more with
  `RBITCOIN_IO=pread`.
