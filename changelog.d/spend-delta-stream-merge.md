Changed

- **`spend_delta` checkpoint merges stream in bounded chunks.** Touched pages are processed in chunks capped by `Policy::merge_chunk_bytes` (default 8 MiB). Each chunk reads committed records, merges them, and appends straight to the active segment before the next chunk, instead of buffering all read and merged records in RAM at once. On-disk format and crash-recovery semantics are unchanged.
