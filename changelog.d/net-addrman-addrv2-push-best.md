Changed

- **A full address book learns an `addrv2` message in one pass.** Each
  learned row that needed room scanned the whole book for a victim up to
  three times and rebuilt its order, under the book lock on a network
  worker: up to 1,000 rows against 8,192. One message now resumes each
  scan where the last row left it, and the victims are the same. Turning a
  network off drops its rows in one pass, not one rebuild per row (#2889).
- **`addrv2` messages are serialized for the debug log only when that line
  is kept.** Each received message was copied and serialized, and each
  relayed batch serialized, to report a byte count with P2P debug logging
  off (#2889).
- **Connecting a block no longer copies the cached best-chain history.**
  The block cache copied every hash below its body window on each connect
  to drop bodies already gone. It now drops the one body that leaves the
  window (#2889).
