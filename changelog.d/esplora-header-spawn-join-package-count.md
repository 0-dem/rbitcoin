Changed

- **`/block-height/:h` and `/block/:hash/header` use the same store-read path as other Esplora routes.** They no longer read the store outside the Esplora store read budget (#2889).
- **Electrum `broadcast_package` and `testmempoolaccept` check the member count before decoding.** Every member was hex-decoded before an over-count array was refused. A package with more than 25 members is refused before hex decoding (`broadcast_package` returns `package too large count=N` without the weight, which requires decoded members) (#2889).
