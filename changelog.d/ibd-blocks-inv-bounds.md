Security

- **Bound IBD `BlocksInv` fan-out and lock lookups.** IBD now deduplicates block hashes and caps them at 128 per `inv`. The `BlocksInv` peer event checks an in-memory height lookup instead of a disk-backed one while holding the shared coordinator lock.
