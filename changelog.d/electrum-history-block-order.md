Fixed

- Electrum `get_history` and the Esplora socket's `/internal/.../history` list
  the confirmed transactions of one block in their order in the block, as the
  Electrum protocol says, not by txid. The status hash of a script with two or
  more transactions in one block changes once, and matches other servers
  (#2874).
- Esplora history pages order the transactions of one block the same way, as
  mempool/electrs does: last first by default, first to last with `order=asc`,
  also on the multi-address `POST` routes. They were ordered by txid.
