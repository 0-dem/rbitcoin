Fixed

- **1p1c pairs, packages, and `submitpackage` now commit atomically under one write lock.** All member scripts are staged before the commit, then the whole batch commits, trims once, and rolls back if any member fails or the trim drops one. Deaths are synced once, and side tables and announcements are published before the lock is released. Tentative mempool marks and asynchronous package/pair rollback paths are removed. Reorg re-acceptance keeps its existing slot-table protection.
