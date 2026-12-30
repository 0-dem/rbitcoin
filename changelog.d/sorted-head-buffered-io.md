Changed

- **Sealing and walking scripthash heads make far fewer syscalls.** Sealing streams through a 1 MiB buffer instead of two `write`s per record. Walking occupied heads reads about 1 MiB per `pread` instead of one record or one slot. L0 to L1 compaction holds the sealed-ovf lock for that much less time (#2889).
- **A crash while sealing a scripthash overflow segment no longer leaves a torn data file under its live name.** The data file is written to a temp file, synced, and renamed into place after its `.idx` and `.fuse8`.
