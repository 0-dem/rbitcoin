Fixed

- **New mempool transactions are queued for announcement before peers are woken.** Waking sessions now see the transaction in their first announcement batch (`p2p_leak_tx.py`).
- **A peer's waiting request for an orphan parent now fails when that peer sends a rejected transaction unsolicited.** The request moves on to another peer instead of stalling (`p2p_opportunistic_1p1c.py`).
