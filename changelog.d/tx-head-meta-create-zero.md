Fixed

- **A `tx.head` meta with a segment that starts at create 0 is rebuilt.** It
  was opened, and lookups in that segment found nothing.
