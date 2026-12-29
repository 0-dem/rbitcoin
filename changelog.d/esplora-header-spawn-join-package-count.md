Changed

- **`/block-height/:h` and `/block/:hash/header` read the store off the
  async worker.** They read it on a Tokio worker, outside the Esplora store
  read budget. They now run in `spawn_join`, as the other store routes do
  (#2889).
- **Electrum `broadcast_package` and `testmempoolaccept` check the member
  count before decoding.** Every member was hex-decoded before an
  over-count array was refused. More than 25 members is now refused first:
  `testmempoolaccept` with its existing message, `broadcast_package` with
  `package too large count=N` (without the weight, which needs the decoded
  members) (#2889).
