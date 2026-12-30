Added

- **`--peer-mempool-sync` asks `--connect` peers for their mempool.** Off
  by default. When set, the node sends BIP35 `mempool` to each `--connect`
  or `--trust-peer` peer that relays transactions after tx relay turns on,
  and repeats up to five more times, waiting 1, 2, 4, 8, and 16 minutes after
  the prior request and only once the backlog has drained, resetting after a
  tx-relay pause.
  This fetches both transactions announced while this node was down or paused
  and transactions loaded later by a peer still reading `mempool.dat`. A Core
  peer must grant `whitelist=mempool@<address>` to this node, or it
  disconnects, so addrman, `addnode`-only, block-relay-only, feeler and
  inbound peers are never asked; with neither set the node warns at startup
  that no peer is asked. Announcements from such a peer over the per-peer
  tracker cap wait in a backlog and are requested in the order they arrived;
  any other peer that overruns the cap is still disconnected. The backlog
  size matches the maximum number of transactions the peer's mempool can hold, from
  `--peer-mempool-max-mb` (default 300, Core's `-maxmempool` default):
  513,698 entries, at most 16,952,034 bytes per session.
