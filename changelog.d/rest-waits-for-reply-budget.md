Changed

- **A REST request waits up to 30 s when other replies fill the 64 MiB
  budget,** then gets 503. It got the 503 at once.
