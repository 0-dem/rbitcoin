Fixed

- **IBD no longer stalls when a fork switch or dead-end rewind happens at or above the confirmed tip.** The queue and scan bounds are now clamped to the retained queued height. This covers dead-path drops, rewinds, challenger promotion, heavier-chain adoption, and unproved-queue replacement (#3091).
