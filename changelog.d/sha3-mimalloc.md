Changed

- **Tor v3 checksums use an in-tree SHA3-256.** The `sha3` crate is gone. It was used only for the two-byte onion checksum and pulled in a second `cpufeatures`.
- **rust-bitcoin builds with `std` only.** The default also turned on `secp-recovery`. Nothing in the node recovers a public key from a signature.
- **Product binaries link mimalloc 3.7.3.** `rbitcoin-node` and `rbitcoin-cli` use the `mimalloc` crate, which Microsoft now publishes from the mimalloc repository. Secure mode stays off, as before.
