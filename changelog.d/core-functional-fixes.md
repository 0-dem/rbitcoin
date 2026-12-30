Fixed

- **New pool transactions are enqueued into `inv_buckets` before waking peers with `MempoolAnnounce`,** so waking sessions see the transaction in `inv_to_send` on first wake (`p2p_leak_tx.py`).
- **A peer's waiting `orphan_parent` request fails when that peer delivers a rejected transaction unsolicited,** so the request moves on to another peer instead of stalling (`p2p_opportunistic_1p1c.py`).
