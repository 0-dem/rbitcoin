Fixed

- **Disconnecting an outbound peer that is not in the address book no longer leaves an orphan `last_seen` timestamp.** Evicted, `--connect`, and proxy-name targets no longer seed stale times onto later re-adds instead of the five-day first-serve backdate.
