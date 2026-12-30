Fixed

- **JSON-RPC `stop` now waits up to 2 s for in-flight RPC calls before
  shutting down the RPC listener.** Previously, the 50 ms stop watcher or a
  stop during catch-up could exit before `finish_tip_follow_wake` ran its
  drain loop (#3095).
