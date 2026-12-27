Fixed

- **Disconnecting an outbound peer absent from the address book no longer leaves an orphan `last_seen` timestamp.** `AddrMan::note_disconnected_addr` and `AddrMan::merge_seen_from` now skip addresses absent from `by_addr`, so evicted, `--connect`, and proxy-name targets do not seed stale times onto later re-adds instead of the five-day first-serve backdate.

