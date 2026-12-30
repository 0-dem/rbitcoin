Fixed

- **Orphans are evicted by DoS score when the orphanage is full.** Global latency, count, and weight caps evict the oldest announcement from the highest DoS-score peer (Core `TxOrphanage` accounting), keeping honest peers' orphans across floods.
