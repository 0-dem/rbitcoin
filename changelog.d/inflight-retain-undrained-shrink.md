Changed

- **IBD shrinks oversized in-flight create buffers and skips redundant `tx.head` probes for retained creates.** `InFlight` shrinks its create map and out-window buffers after prune and disconnect drops, and `UndrainedCreates` aligns with load's retained band via a monotone prune floor.
