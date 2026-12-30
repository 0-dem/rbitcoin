Fixed

- **JSON-RPC `stop` now waits up to 2 s for in-flight RPC calls before shutting down the RPC listener.** Previously, the 50 ms stop watcher or a stop during catch-up could exit before the drain loop ran (#3095).
