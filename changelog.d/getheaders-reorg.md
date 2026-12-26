Fixed

- **A peer that asks for headers during a reorg is no longer disconnected.** A
  `getheaders` or `getblocks` reply that met a shortened chain ended the
  session, and one that met a replaced block could mix two branches. The reply
  now ends there. (#2966)
