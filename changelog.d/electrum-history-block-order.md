Fixed

- **Electrum `get_history` and the Esplora socket's `/internal/.../history` list a block's confirmed transactions in block order.** They no longer order them by txid, as the Electrum protocol says. The status hash of a script with two or more transactions in one block changes once, and matches other servers (#2874).
- **Esplora history pages order a block's transactions the same way.** As mempool/electrs does, they are last first by default and first to last with `order=asc`, also on the multi-address `POST` routes. They were ordered by txid.
